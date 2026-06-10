//! Thumb-32 immediate-shift specs.
//!
//! Phase S-2 Steps 147-149: LSL/LSR/ASR/ROR.W Rd, Rm, #imm5 register-form
//! shifts (DataProcReg with Rn=15 baked), S=0 and S=1 variants. Shared
//! helpers live in the parent module (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 147 — LSL.W Rd, Rm, #imm5 register-form shift (1 spec)
// ---------------------------------------------------------------------------
//
// Thumb-32 LSL by immediate (DataProcReg op4=0010 with Rn=15, type=00,
// imm5 in 1..=31). Same encoding base as MOV.W (Rn=15 baked) — only
// imm3/imm2 carry a non-zero shift amount.
//
// Encoding (T2):
//   hw1 = 1110 1010 0100 1111   = 0xEA4F (S=0, op4=0010, Rn=15)
//   hw2 = 0 imm3 Rd imm2 00 Rm  (type=00 LSL)
//
// In u32 (hw2 << 16) | hw1:
//   - Rd   at [27:24] (4 bits)
//   - Rm   at [19:16] (4 bits)
//   - imm3 at [30:28] (3 bits, high part of imm5)
//   - imm2 at [23:22] (2 bits, low part of imm5)
//   - type at [21:20] = 00 (LSL, baked into base)
//
// Base: u32 = 0x0000_EA4F.
//
// Operand `imm5` declared as a split field across [30:28] and [23:22]
// so the framework concatenates the value MSB-first: imm5 = imm3:imm2.
//
// Operation:
//   Rd = Rm << imm5
// (S=0 → no flag updates.) imm5 restricted to 1..=31; imm5=0 is the
// MOV (no-shift) form already covered by MOV_W.

const LSL_W_IMM_FIELDS: &[OperandField] = &[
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

const LSL_W_IMM_OPERANDS: &[OperandDef] = &[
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

fn setup_lsl_w_imm(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rm = ops[1] as u8;
    state.reg.write_reg(rm, ops[3] as u32);
}

fn prop_lsl_w_imm_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let expected = pre.reg.read_reg(rm) << imm5;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LSL.W imm Rd != Rm << imm5"))
    }
}

fn prop_lsl_w_imm_rm_unchanged_unless_aliased(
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
        Err(PropFailure::new("LSL.W imm must not modify Rm (Rd != Rm)"))
    }
}

const LSL_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rm << imm5",
        check: PropertyCheck::Custom(prop_lsl_w_imm_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_lsl_w_imm_rm_unchanged_unless_aliased),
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

pub const LSL_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "LSL.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-immediate)",
    encoding: Encoding {
        base: 0x0000_EA4F,
        width: 4,
        operand_fields: LSL_W_IMM_FIELDS,
    },
    operands: LSL_W_IMM_OPERANDS,
    setup: setup_lsl_w_imm,
    execute: execute_thumb16,
    properties: LSL_W_IMM_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 148 — LSR/ASR/ROR.W Rd, Rm, #imm5 register-form shift (3 specs)
// ---------------------------------------------------------------------------
//
// Companions to LSL_W_IMM (Step 147). Same encoding shape with the
// type field at u32[21:20] selecting the shift kind:
//   00 LSL (Step 147)
//   01 LSR
//   10 ASR
//   11 ROR
//
// Bases (u32 = 0x0000_EA4F | (type << 20)):
//   LSR.W: 0x0010_EA4F
//   ASR.W: 0x0020_EA4F
//   ROR.W: 0x0030_EA4F
//
// imm5 in 1..=31 to skip the imm5=0 special cases:
//   LSR #0 = LSR #32 (zeroes out result, but value-of-imm5=0 is not what
//                     we'd test here — defer to a separate spec)
//   ASR #0 = ASR #32 (sign-fills, similar)
//   ROR #0 = RRX     (rotate-right-with-extend through C — separate)
//
// Operations:
//   LSR.W: Rd = Rm >> imm5            (logical, zero-fill)
//   ASR.W: Rd = (Rm as i32) >> imm5   (arithmetic, sign-fill)
//   ROR.W: Rd = Rm.rotate_right(imm5)
//
// S=0 → no flag updates.

const SHIFT_W_IMM_FIELDS: &[OperandField] = &[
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

const SHIFT_W_IMM_OPERANDS: &[OperandDef] = &[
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

fn setup_shift_w_imm(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rm = ops[1] as u8;
    state.reg.write_reg(rm, ops[3] as u32);
}

fn prop_lsr_w_imm_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let expected = pre.reg.read_reg(rm) >> imm5;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LSR.W imm Rd != Rm >> imm5"))
    }
}

fn prop_asr_w_imm_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let expected = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ASR.W imm Rd != (Rm as i32) >> imm5"))
    }
}

fn prop_ror_w_imm_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let expected = pre.reg.read_reg(rm).rotate_right(imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ROR.W imm Rd != ROR(Rm, imm5)"))
    }
}

fn prop_shift_w_imm_rm_unchanged_unless_aliased(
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
        Err(PropFailure::new(
            "shift.W imm must not modify Rm (Rd != Rm)",
        ))
    }
}

const LSR_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rm >> imm5",
        check: PropertyCheck::Custom(prop_lsr_w_imm_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_shift_w_imm_rm_unchanged_unless_aliased),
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

const ASR_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == (Rm as i32) >> imm5",
        check: PropertyCheck::Custom(prop_asr_w_imm_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_shift_w_imm_rm_unchanged_unless_aliased),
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

const ROR_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == ROR(Rm, imm5)",
        check: PropertyCheck::Custom(prop_ror_w_imm_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_shift_w_imm_rm_unchanged_unless_aliased),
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

pub const LSR_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "LSR.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-immediate)",
    encoding: Encoding {
        base: 0x0010_EA4F,
        width: 4,
        operand_fields: SHIFT_W_IMM_FIELDS,
    },
    operands: SHIFT_W_IMM_OPERANDS,
    setup: setup_shift_w_imm,
    execute: execute_thumb16,
    properties: LSR_W_IMM_PROPERTIES,
};

pub const ASR_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "ASR.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-immediate)",
    encoding: Encoding {
        base: 0x0020_EA4F,
        width: 4,
        operand_fields: SHIFT_W_IMM_FIELDS,
    },
    operands: SHIFT_W_IMM_OPERANDS,
    setup: setup_shift_w_imm,
    execute: execute_thumb16,
    properties: ASR_W_IMM_PROPERTIES,
};

pub const ROR_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "ROR.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-immediate)",
    encoding: Encoding {
        base: 0x0030_EA4F,
        width: 4,
        operand_fields: SHIFT_W_IMM_FIELDS,
    },
    operands: SHIFT_W_IMM_OPERANDS,
    setup: setup_shift_w_imm,
    execute: execute_thumb16,
    properties: ROR_W_IMM_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 149 — LSLS/LSRS/ASRS/RORS.W Rd, Rm, #imm5 S=1 (4 specs)
// ---------------------------------------------------------------------------
//
// Flag-setting companions to Step 147-148. Same encoding with hw1 bit 4
// = 1 (S=1). NZ from result, C from shifter carry_out, V unchanged.
//
// Bases (u32 = 0x0000_EA5F | (type << 20)):
//   LSLS.W: 0x0000_EA5F  (type=00)
//   LSRS.W: 0x0010_EA5F  (type=01)
//   ASRS.W: 0x0020_EA5F  (type=10)
//   RORS.W: 0x0030_EA5F  (type=11)
//
// Operations (imm5 in 1..=31, S=1):
//   LSLS.W: Rd = Rm << imm5;   C = (Rm >> (32 - imm5)) & 1
//   LSRS.W: Rd = Rm >> imm5;   C = (Rm >> (imm5 - 1)) & 1
//   ASRS.W: Rd = (Rm as i32) >> imm5;  C = (Rm >> (imm5 - 1)) & 1
//   RORS.W: Rd = ROR(Rm, imm5);        C = (Rm >> (imm5 - 1)) & 1
//
// N = bit31(Rd), Z = (Rd == 0), V unchanged.

#[inline]
fn shifts_w_imm_compute(type_kind: u8, rm_val: u32, imm5: u32) -> (u32, bool) {
    match type_kind {
        0 => {
            // LSL
            let r = rm_val << imm5;
            let c = ((rm_val >> (32 - imm5)) & 1) != 0;
            (r, c)
        }
        1 => {
            // LSR
            let r = rm_val >> imm5;
            let c = ((rm_val >> (imm5 - 1)) & 1) != 0;
            (r, c)
        }
        2 => {
            // ASR
            let r = ((rm_val as i32) >> imm5) as u32;
            let c = ((rm_val >> (imm5 - 1)) & 1) != 0;
            (r, c)
        }
        3 => {
            // ROR
            let r = rm_val.rotate_right(imm5);
            let c = ((rm_val >> (imm5 - 1)) & 1) != 0;
            (r, c)
        }
        _ => (0, false),
    }
}

fn prop_shifts_w_imm_full(
    type_kind: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let (r, c) = shifts_w_imm_compute(type_kind, pre.reg.read_reg(rm), imm5);
    if post.reg.read_reg(rd) != r
        || post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

fn prop_lsls_w_imm(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_shifts_w_imm_full(
        0,
        "LSLS.W imm Rd/NZC != Rm<<imm5 / NZ / bit(32-imm5)",
        p,
        q,
        o,
    )
}
fn prop_lsrs_w_imm(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_shifts_w_imm_full(
        1,
        "LSRS.W imm Rd/NZC != Rm>>imm5 / NZ / bit(imm5-1)",
        p,
        q,
        o,
    )
}
fn prop_asrs_w_imm(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_shifts_w_imm_full(
        2,
        "ASRS.W imm Rd/NZC != (i32)Rm>>imm5 / NZ / bit(imm5-1)",
        p,
        q,
        o,
    )
}
fn prop_rors_w_imm(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_shifts_w_imm_full(
        3,
        "RORS.W imm Rd/NZC != ROR(Rm,imm5) / NZ / bit(imm5-1)",
        p,
        q,
        o,
    )
}

fn prop_shifts_w_imm_rm_unchanged_unless_aliased(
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
        Err(PropFailure::new(
            "shifts S-form imm must not modify Rm (Rd != Rm)",
        ))
    }
}

const LSLS_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZC == (Rm<<imm5, NZ(result), bit(32-imm5))",
        check: PropertyCheck::Custom(prop_lsls_w_imm),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_shifts_w_imm_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const LSRS_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZC == (Rm>>imm5, NZ(result), bit(imm5-1))",
        check: PropertyCheck::Custom(prop_lsrs_w_imm),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_shifts_w_imm_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ASRS_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZC == ((i32)Rm>>imm5, NZ(result), bit(imm5-1))",
        check: PropertyCheck::Custom(prop_asrs_w_imm),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_shifts_w_imm_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const RORS_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZC == (ROR(Rm,imm5), NZ(result), bit(imm5-1))",
        check: PropertyCheck::Custom(prop_rors_w_imm),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_shifts_w_imm_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LSLS_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "LSLS.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-imm, S=1)",
    encoding: Encoding {
        base: 0x0000_EA5F,
        width: 4,
        operand_fields: SHIFT_W_IMM_FIELDS,
    },
    operands: SHIFT_W_IMM_OPERANDS,
    setup: setup_shift_w_imm,
    execute: execute_thumb16,
    properties: LSLS_W_IMM_PROPERTIES,
};

pub const LSRS_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "LSRS.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-imm, S=1)",
    encoding: Encoding {
        base: 0x0010_EA5F,
        width: 4,
        operand_fields: SHIFT_W_IMM_FIELDS,
    },
    operands: SHIFT_W_IMM_OPERANDS,
    setup: setup_shift_w_imm,
    execute: execute_thumb16,
    properties: LSRS_W_IMM_PROPERTIES,
};

pub const ASRS_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "ASRS.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-imm, S=1)",
    encoding: Encoding {
        base: 0x0020_EA5F,
        width: 4,
        operand_fields: SHIFT_W_IMM_FIELDS,
    },
    operands: SHIFT_W_IMM_OPERANDS,
    setup: setup_shift_w_imm,
    execute: execute_thumb16,
    properties: ASRS_W_IMM_PROPERTIES,
};

pub const RORS_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "RORS.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-imm, S=1)",
    encoding: Encoding {
        base: 0x0030_EA5F,
        width: 4,
        operand_fields: SHIFT_W_IMM_FIELDS,
    },
    operands: SHIFT_W_IMM_OPERANDS,
    setup: setup_shift_w_imm,
    execute: execute_thumb16,
    properties: RORS_W_IMM_PROPERTIES,
};
// ---------------------------------------------------------------------------

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB32_SHIFT_IMM_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&LSL_W_IMM),
    match_entry(&LSR_W_IMM),
    match_entry(&ASR_W_IMM),
    match_entry(&ROR_W_IMM),
    match_entry(&LSLS_W_IMM),
    match_entry(&LSRS_W_IMM),
    match_entry(&ASRS_W_IMM),
    match_entry(&RORS_W_IMM),
];
