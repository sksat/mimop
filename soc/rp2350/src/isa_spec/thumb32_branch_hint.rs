//! Thumb-32 wide branch and preload-hint specs.
//!
//! Phase S-2 Steps 84-86 (B.W T4 unconditional, B`<cond>`.W T3, PLD imm T3)
//! and Step 115 (PLI imm T3). Shared helpers live in the parent module
//! (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 84 — B.W label (Thumb-2, T4 unconditional, M33-only)
// ---------------------------------------------------------------------------
//
// 32-bit unconditional branch with the same 25-bit signed offset
// encoding as BL but without the LR write.
//
// Encoding (T4):
//   hw1 = 11110 S imm10
//   hw2 = 10 J1 1 J2 imm11    (bit 14 = 0 distinguishes from BL)
//   offset = sign_extend25(S:I1:I2:imm10:imm11:0)
//   I1 = !(J1 ^ S), I2 = !(J2 ^ S)
//
// In u32 form (hw2 << 16) | hw1, the encoded 24-bit raw operand
// `S:J1:J2:imm10:imm11` is spread across 5 discontiguous slices,
// identical to BL's layout (the executor's `bl_offset_from_encoded`
// formula is reused for the property's expected target).
//
// Base: u32 = 0x9000_F000 (BL is 0xD000_F000; differs only in
// hw2[14], the BL/B.W marker).
//
// Operation:
//   PC = (pre.PC + 4) + offset
//   LR unchanged (unlike BL)

fn setup_b_uncond_wide(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_b_uncond_wide_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let encoded = ops[0] as u32;
    let offset = bl_offset_from_encoded(encoded);
    let expected = pre.reg.pc().wrapping_add(4).wrapping_add(offset as u32);
    if post.reg.pc() == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "B.W T4 PC target mismatch against BL reference formula",
        ))
    }
}

const B_UNCOND_WIDE_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC == pre.PC + 4 + sign_extend25(S:I1:I2:imm10:imm11:0)",
        check: PropertyCheck::Custom(prop_b_uncond_wide_pc),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
    },
    Property {
        name: "LR unchanged (B.W does not link)",
        check: PropertyCheck::Custom(prop_lr_unchanged),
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
];

pub const B_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "B.W (Thumb-2, T4 unconditional)",
    encoding: Encoding {
        base: 0x9000_F000,
        width: 4,
        // Same MSB-first slice layout as BL: v[23] = S, v[22] = J1,
        // v[21] = J2, v[20:11] = imm10, v[10:0] = imm11.
        operand_fields: &[OperandField {
            name: "encoded_imm",
            bits: &[
                BitRange { lsb: 10, width: 1 },
                BitRange { lsb: 29, width: 1 },
                BitRange { lsb: 27, width: 1 },
                BitRange { lsb: 0, width: 10 },
                BitRange { lsb: 16, width: 11 },
            ],
        }],
    },
    operands: &[OperandDef {
        name: "encoded_imm",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFF_FFFF,
        },
    }],
    setup: setup_b_uncond_wide,
    execute: execute_thumb16,
    properties: B_UNCOND_WIDE_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 85 — B<cond>.W T3 (wide conditional branch, M33-only)
// ---------------------------------------------------------------------------
//
// Wider-range conditional branch than the 16-bit B<cond> T1 form:
// 21-bit signed offset (vs. T1's 9-bit) and 4-byte instruction width
// (so the not-taken fall-through advances PC by 4, not 2).
//
// Encoding (T3):
//   hw1 = 11110 S cond imm6      (cond at [9:6], imm6 at [5:0])
//   hw2 = 10 J1 0 J2 imm11        (bit 12 = 0 distinguishes from B.W T4)
//   offset = sign_extend((S<<20) | (J2<<19) | (J1<<18) | (imm6<<12)
//                        | (imm11<<1), 21)
//   cond ∈ 0..=13  (14, 15 reserved)
//
// In u32 (hw2 << 16) | hw1:
//   - imm6 at [5:0]      (6 bits)
//   - cond at [9:6]      (4 bits)
//   - S at bit 10
//   - imm11 at [26:16]   (11 bits)
//   - J2 at bit 27
//   - J1 at bit 29
//
// Base: u32 = 0x8000_F000 (hw1 = 0xF000, hw2 = 0x8000).
//
// Operation:
//   taken:     PC = (pre.PC + 4) + offset
//   not taken: PC = pre.PC + 4   (T3 is 4 bytes)

/// Reference: raw 20-bit `S:J2:J1:imm6:imm11` → signed branch offset
/// in bytes (mirrors the cpu::decode formula for T3 conditional).
const fn b_cond_w_offset_from_encoded(encoded: u32) -> i32 {
    let s = (encoded >> 19) & 1;
    let j2 = (encoded >> 18) & 1;
    let j1 = (encoded >> 17) & 1;
    let imm6 = (encoded >> 11) & 0x3F;
    let imm11 = encoded & 0x7FF;
    let imm = (s << 20) | (j2 << 19) | (j1 << 18) | (imm6 << 12) | (imm11 << 1);
    let shift = 32 - 21;
    ((imm << shift) as i32) >> shift
}

const B_COND_W_OP_COND: usize = 0;
const B_COND_W_OP_ENC: usize = 1;
const B_COND_W_OP_INIT_N: usize = 2;
const B_COND_W_OP_INIT_Z: usize = 3;
const B_COND_W_OP_INIT_C: usize = 4;
const B_COND_W_OP_INIT_V: usize = 5;

const B_COND_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "cond",
        bits: &[BitRange { lsb: 6, width: 4 }],
    },
    OperandField {
        name: "encoded_imm",
        // MSB-first across 5 slices of the u32 instruction word:
        //   v[19] = S      → u32 bit 10
        //   v[18] = J2     → u32 bit 27
        //   v[17] = J1     → u32 bit 29
        //   v[16:11] = imm6 → u32 [5:0]
        //   v[10:0]  = imm11 → u32 [26:16]
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 27, width: 1 },
            BitRange { lsb: 29, width: 1 },
            BitRange { lsb: 0, width: 6 },
            BitRange { lsb: 16, width: 11 },
        ],
    },
];

const B_COND_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "cond",
        kind: OperandKind::Immediate { min: 0, max: 13 },
    },
    OperandDef {
        name: "encoded_imm",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xF_FFFF, // 20 bits
        },
    },
    OperandDef {
        name: "init_N",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_Z",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_V",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_b_cond_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.apsr.n = ops[B_COND_W_OP_INIT_N] != 0;
    state.reg.apsr.z = ops[B_COND_W_OP_INIT_Z] != 0;
    state.reg.apsr.c = ops[B_COND_W_OP_INIT_C] != 0;
    state.reg.apsr.v = ops[B_COND_W_OP_INIT_V] != 0;
}

fn prop_b_cond_w_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let cond = ops[B_COND_W_OP_COND] as u8;
    let encoded = ops[B_COND_W_OP_ENC] as u32;
    let taken = eval_cond_b(cond, &pre.reg.apsr);
    let expected = if taken {
        let offset = b_cond_w_offset_from_encoded(encoded);
        pre.reg.pc().wrapping_add(4).wrapping_add(offset as u32)
    } else {
        pre.reg.pc().wrapping_add(4)
    };
    if post.reg.pc() == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "B<cond>.W PC mismatch (taken/not-taken target; not-taken += 4)",
        ))
    }
}

const B_COND_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC matches taken/not-taken target (4-byte fallthrough)",
        check: PropertyCheck::Custom(prop_b_cond_w_pc),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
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
];

pub const B_COND_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "B<cond>.W (Thumb-2, T3)",
    encoding: Encoding {
        base: 0x8000_F000,
        width: 4,
        operand_fields: B_COND_W_FIELDS,
    },
    operands: B_COND_W_OPERANDS,
    setup: setup_b_cond_w,
    execute: execute_thumb16,
    properties: B_COND_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 86 — PLD (immediate, T3) — Preload hint (M33-only)
// ---------------------------------------------------------------------------
//
// PLD/PLI are M33 cache-preload hint instructions. The emulator treats
// every preload variant as a no-op architecturally (no flag, register,
// or memory side effects beyond PC advance). This spec covers the PLD
// immediate T3 form; the same DecodedInsn::PreloadHint also matches PLI
// and the literal/register forms — those would need separate specs to
// exercise their encodings, but a single representative is enough to
// pin the "hints don't disturb state" invariant.
//
// Encoding (T3):
//   hw1 = 1111 1000 1001 Rn          (S=0, U=1, size=00, L=1)
//   hw2 = 1111 imm12                  (Rt = 15 baked in, encoding the hint)
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]      (4 bits)
//   - imm12 at [27:16] (12 bits)
//
// Base: 0xF000_F890 (hw1 = 0xF890, hw2 = 0xF000).
//
// Operand: Rn restricted to r0..=r12 to avoid Rn=15 (which would
// re-encode as the PC-relative PLD literal form, not Rn-relative).

const PLD_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const PLD_OPERANDS: &[OperandDef] = &[
    OperandDef {
        // Any base register including SP/LR is architecturally valid for a
        // preload; Rn=15 is the separate literal form (PLD [PC, #±imm]).
        name: "Rn",
        kind: OperandKind::Register { max: 14 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0xFFF },
    },
];

fn setup_pld(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_pld_no_state_change(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.r[..13] != post.reg.r[..13] {
        return Err(PropFailure::new("PLD must not modify any GPR"));
    }
    if pre.reg.sp_main() != post.reg.sp_main() || pre.reg.sp_process() != post.reg.sp_process() {
        return Err(PropFailure::new("PLD must not modify SP (either bank)"));
    }
    if pre.reg.lr() != post.reg.lr() {
        return Err(PropFailure::new("PLD must not modify LR"));
    }
    Ok(())
}

const PLD_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs/SP/LR unchanged (PLD is a hint)",
        check: PropertyCheck::Custom(prop_pld_no_state_change),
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

pub const PLD_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "PLD [Rn, #imm12] (Thumb-2, T3)",
    encoding: Encoding {
        base: 0xF000_F890,
        width: 4,
        operand_fields: PLD_FIELDS,
    },
    operands: PLD_OPERANDS,
    setup: setup_pld,
    execute: execute_thumb16,
    properties: PLD_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 115 — PLI imm T3 preload-instruction hint (M33-only)
// ---------------------------------------------------------------------------
//
// Companion to Step 86's PLD imm T3. PLI is the "Preload Instruction"
// hint — like PLD but with S = 1 in the encoding. The decoder maps
// both to DecodedInsn::PreloadHint, so the executor treats them
// identically as no-ops. The spec confirms the runner can drive the
// PLI encoding through fetch+decode+execute without disturbing
// architectural state.
//
// Encoding (T3):
//   hw1 = 1111 1001 0001 Rn   (S=1, U=1, size=00, L=1)
//   hw2 = 1111 imm12          (Rt=15 baked in, encoding the hint)
//
// In u32: Rn at [3:0], imm12 at [27:16], Rt=15 baked at u32 [31:28].
// Base: 0xF000_F990.

const PLI_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const PLI_OPERANDS: &[OperandDef] = &[
    OperandDef {
        // Any base register including SP/LR is architecturally valid for a
        // preload; Rn=15 is the separate literal form (PLD [PC, #±imm]).
        name: "Rn",
        kind: OperandKind::Register { max: 14 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0xFFF },
    },
];

fn setup_pli(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_pli_no_state_change(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.r[..13] != post.reg.r[..13] {
        return Err(PropFailure::new("PLI must not modify any GPR"));
    }
    if pre.reg.sp_main() != post.reg.sp_main() || pre.reg.sp_process() != post.reg.sp_process() {
        return Err(PropFailure::new("PLI must not modify SP (either bank)"));
    }
    if pre.reg.lr() != post.reg.lr() {
        return Err(PropFailure::new("PLI must not modify LR"));
    }
    Ok(())
}

const PLI_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs/SP/LR unchanged (PLI is a hint)",
        check: PropertyCheck::Custom(prop_pli_no_state_change),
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

pub const PLI_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "PLI [Rn, #imm12] (Thumb-2, T3)",
    encoding: Encoding {
        base: 0xF000_F990,
        width: 4,
        operand_fields: PLI_FIELDS,
    },
    operands: PLI_OPERANDS,
    setup: setup_pli,
    execute: execute_thumb16,
    properties: PLI_PROPERTIES,
};

// ===========================================================================
// PreloadHint: remaining real forms + permissive residual (S-2 closure)
//
// The decoder routes every `Rt=15, L=1, size=00` load/store-single word to
// DecodedInsn::PreloadHint (executor: architectural no-op). Beyond the T3
// positive-imm12 forms above, the real encodings in that space are:
//
//   literal  (Rn=15): hw1 = 1111 1000 U001 1111, hw2 = 1111 imm12
//   neg-imm8 (T2):    hw1 = 1111 100S 0001 Rn,   hw2 = 1111 1100 imm8
//   register (T1):    hw1 = 1111 100S 0001 Rn,   hw2 = 1111 0000 00ii Rm
//
// Everything else in the U=0 half is unallocated hint space the decoder
// accepts permissively; PRELOAD_RESERVED claims it with a guard excluding
// the real-form hw2 patterns (NOP_RESERVED precedent). After this family
// the only PreloadHint gap left is Rm=PC on the register form (60 words
// per spec, annotated RegisterDomainNarrowing).
// ===========================================================================

const PLD_LIT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "U",
        bits: &[BitRange { lsb: 7, width: 1 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const PLD_LIT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "U",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0xFFF },
    },
];

thumb32_spec!(
    PLD_LIT,
    "PLD [PC, #+/-imm12] (Thumb-2, literal)",
    0xF000_F81F,
    PLD_LIT_FIELDS,
    PLD_LIT_OPERANDS,
    setup_pld,
    PLD_PROPERTIES
);
thumb32_spec!(
    PLI_LIT,
    "PLI [PC, #+/-imm12] (Thumb-2, literal)",
    0xF000_F91F,
    PLD_LIT_FIELDS,
    PLD_LIT_OPERANDS,
    setup_pld,
    PLI_PROPERTIES
);

const PLD_NEG_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const PLD_NEG_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 14 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

thumb32_spec!(
    PLD_NEG,
    "PLD [Rn, #-imm8] (Thumb-2, T2)",
    0xFC00_F810,
    PLD_NEG_FIELDS,
    PLD_NEG_OPERANDS,
    setup_pld,
    PLD_PROPERTIES
);
thumb32_spec!(
    PLI_NEG,
    "PLI [Rn, #-imm8] (Thumb-2, T2)",
    0xFC00_F910,
    PLD_NEG_FIELDS,
    PLD_NEG_OPERANDS,
    setup_pld,
    PLI_PROPERTIES
);

const PLD_REG_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm2",
        bits: &[BitRange { lsb: 20, width: 2 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const PLD_REG_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 14 },
    },
    OperandDef {
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        // Rm=15 (PC offset register) is UNPREDICTABLE — excluded and
        // annotated RegisterDomainNarrowing on the MatchEntry.
        name: "Rm",
        kind: OperandKind::Register { max: 14 },
    },
];

thumb32_spec!(
    PLD_REG,
    "PLD [Rn, Rm, LSL #imm2] (Thumb-2, T1 register)",
    0xF000_F810,
    PLD_REG_FIELDS,
    PLD_REG_OPERANDS,
    setup_pld,
    PLD_PROPERTIES
);
thumb32_spec!(
    PLI_REG,
    "PLI [Rn, Rm, LSL #imm2] (Thumb-2, T1 register)",
    0xF000_F910,
    PLD_REG_FIELDS,
    PLD_REG_OPERANDS,
    setup_pld,
    PLI_PROPERTIES
);

// --- permissive residual: unallocated hint space in the U=0 half ---

const PRELOAD_RESERVED_FIELDS: &[OperandField] = &[
    OperandField {
        name: "S",
        bits: &[BitRange { lsb: 8, width: 1 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "hw2_low",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const PRELOAD_RESERVED_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "S",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 14 },
    },
    OperandDef {
        name: "hw2_low",
        kind: OperandKind::Immediate { min: 0, max: 0xFFF },
    },
];

pub const PRELOAD_RESERVED_OP_HW2: usize = 2;

thumb32_spec!(
    PRELOAD_RESERVED,
    "PLD/PLI unallocated hint space (U=0 residual, executes as NOP)",
    0xF000_F810,
    PRELOAD_RESERVED_FIELDS,
    PRELOAD_RESERVED_OPERANDS,
    setup_pld,
    PLD_PROPERTIES
);

// PLD/PLDW and reserved signed halfword hints share the preload behavior.
const HALF_HINT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "SU",
        bits: &[BitRange { lsb: 7, width: 2 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "offset",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];
const HALF_HINT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "SU",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 15 },
    },
    OperandDef {
        name: "offset",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
];
thumb32_spec!(
    HALF_HINT,
    "Halfword memory hints (Thumb-32)",
    0xf000_f830,
    HALF_HINT_FIELDS,
    HALF_HINT_OPERANDS,
    setup_pld,
    PLD_PROPERTIES
);

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB32_BRANCH_HINT_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&B_W),
    // `cond` is the only narrowed operand: the 4-bit field holds 0..=15, but
    // the spec restricts it to 0..=13 — cond=14 is the AL/B.W T4 alias (a
    // distinct spec) and cond=15 is the secondary instruction class (MRS/MSR/
    // barriers etc., also separately specced). Annotating this is the
    // load-bearing piece for the annotation cross-check (Follow-up ① in
    // THUMB32_COVERAGE.md): every Mrs/Msr/Dmb/Dsb/Isb gap word that
    // `classify_gap_word` labels NarrowedImmediate is actually rejected here,
    // by B<cond>.W's loose mask + cond-domain check — *not* by any
    // sysm/option modeling in the sysreg/barrier specs (their sysm/option are
    // baked into the base, not encoded operands).
    match_entry_annotated(
        &B_COND_W,
        &[CoverageGapReason::ImmediateRangeNarrowing { operand: "cond" }],
    ),
    match_entry_with_guard(&HALF_HINT, |ops| {
        ops[0] & 1 != 0 || ops[1] == 15 || ops[2] < 64 || (0xc00..=0xcff).contains(&ops[2])
    }),
    match_entry(&PLD_IMM),
    match_entry(&PLI_IMM),
    match_entry(&PLD_LIT),
    match_entry(&PLI_LIT),
    match_entry(&PLD_NEG),
    match_entry(&PLI_NEG),
    match_entry_annotated(
        &PLD_REG,
        &[CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" }],
    ),
    match_entry_annotated(
        &PLI_REG,
        &[CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" }],
    ),
    // Guard: exclude the real-form hw2 patterns (neg-imm8 block 0xCxx and
    // the register block 0b000000_ii_mmmm) so the catch-all stays disjoint
    // from PLD/PLI_NEG and PLD/PLI_REG.
    match_entry_with_guard(&PRELOAD_RESERVED, |ops: &[u64]| {
        let hw2 = ops[PRELOAD_RESERVED_OP_HW2];
        (hw2 >> 8) & 0xF != 0b1100 && (hw2 >> 6) & 0x3F != 0
    }),
];
