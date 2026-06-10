//! Thumb-16 branch-family specs (+ BL wide spike).
//!
//! BL label (Thumb-2 T1, the Phase S-2 Step 2 spike, incl.
//! `bl_offset_from_encoded` and its fixture tests), Step 68 (BX, BLX,
//! B uncond, B<cond>) and Step 77 (CBZ / CBNZ). Shared helpers live in
//! the parent module (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// BL label (Thumb-2, T1) — Phase S-2 Step 2 spike
// ---------------------------------------------------------------------------
//
// BL is the Phase S-2 canonical 32-bit (4-byte) Thumb-2 instruction test
// case (DESIGN.md §13.7 "3 命令紙上設計"). It stresses three aspects of
// the IR that Thumb-16 cannot exercise:
//
// 1. **Two-halfword encoding**: the instruction word spans two 16-bit
//    reads at `pc` and `pc+2`. The runner's `write_instruction_word`
//    with `encoding.width = 4` must produce the correct LE byte layout
//    so that `bus.read16(pc)` returns hw1 and `bus.read16(pc+2)` returns
//    hw2.
//
// 2. **Wide spread bit field**: the encoded immediate is distributed
//    across 5 slices of both halfwords (S, J1, J2, imm10, imm11), some
//    in hw1 and some in hw2. The runner's MSB-first split-field
//    assembler must handle BitRange slices that cross the halfword
//    boundary.
//
// 3. **Non-linear bit derivation**: the architectural branch offset
//    uses `I1 = !(J1 XOR S)` and `I2 = !(J2 XOR S)`. We do NOT ask the
//    runner to perform this XOR — instead, the operand is the *raw*
//    24-bit `S:J1:J2:imm10:imm11` pattern the hardware would see on
//    the wire, and the properties decode it with the same formula as
//    `cpu::decode::decode` to compute the reference target.
//
// # Encoding layout (ARMv8-M ARM A7.7.18, T1 form)
//
// ```text
//   hw1: 11110 S imm10             bits [15:11]=11110 (fixed),
//                                  bit  [10]=S,
//                                  bits [9:0]=imm10
//   hw2: 11 J1 1 J2 imm11           bits [15:14]=11 (fixed),
//                                  bit  [13]=J1,
//                                  bit  [12]=1 (fixed, this bit distinguishes
//                                  BL from the unconditional B.W T4 form,
//                                  which shares the outer hw1/hw2[15:14]
//                                  pattern but clears hw2[12]),
//                                  bit  [11]=J2,
//                                  bits [10:0]=imm11
// ```
//
// In the `u32` word the runner assembles, `hw1` occupies bits `[15:0]`
// and `hw2` occupies bits `[31:16]`, matching the `write32` LE layout.
// So the base word (all variable bits zero) is:
//
// ```text
//   hw1 = 0b1111_0000_0000_0000 = 0xF000
//   hw2 = 0b1101_0000_0000_0000 = 0xD000
//   base = (hw2 << 16) | hw1    = 0xD000_F000
// ```
//
// The encoded-immediate operand is a single 24-bit logical value
// `v = S:J1:J2:imm10:imm11` (MSB-first), whose bits are distributed
// via five `BitRange` slices.

fn setup_bl(_state: &mut CpuState, _bus: &mut MockBus, _operands: &[u64]) {
    // BL has no environment operands — only the encoded_imm is
    // generated, and the runner has already placed its bit pattern into
    // the instruction word via `write_instruction_word`. No register
    // pre-state is needed. PC and LR pre-conditions are set by the test
    // crate's `init_rp2350_state` helper.
}

fn execute_bl(state: &mut CpuState, bus: &mut MockBus) {
    execute_one(state, bus, &()).expect("execute_one should succeed on well-formed BL");
}

// ---- Properties ----

fn prop_bl_lr(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    // LR = (pre_pc + 4) | 1 — "next instruction | Thumb bit".
    let expected = pre.reg.pc.wrapping_add(4) | 1;
    if post.reg.lr == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BL LR is not (next_pc | 1); expected link to next Thumb instruction",
        ))
    }
}

fn prop_bl_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let encoded = ops[0] as u32;
    let offset = bl_offset_from_encoded(encoded);
    let expected = pre.reg.pc.wrapping_add(4).wrapping_add(offset as u32);
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BL PC target mismatch against reference decoder",
        ))
    }
}

fn prop_bl_flags_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.apsr == post.reg.apsr {
        Ok(())
    } else {
        Err(PropFailure::new("BL modified APSR (should be unchanged)"))
    }
}

// ---- Spec ----

const BL_ENCODING: Encoding = Encoding {
    // hw1 = 0xF000 (bits [15:11] = 11110)
    // hw2 = 0xD000 (bits [15:14] = 11, bit [12] = 1)
    // In the u32 word: (hw2 << 16) | hw1
    base: 0xD000_F000,
    width: 4,
    operand_fields: &[OperandField {
        name: "encoded_imm",
        // MSB-first 24-bit logical operand `v = S:J1:J2:imm10:imm11`
        // distributed across five slices of the u32 encoding:
        //   v[23]    = S        → u32 bit 10 (hw1 bit 10)
        //   v[22]    = J1       → u32 bit 29 (hw2 bit 13)
        //   v[21]    = J2       → u32 bit 27 (hw2 bit 11)
        //   v[20:11] = imm10    → u32 bits  [9:0] (hw1 bits [9:0])
        //   v[10:0]  = imm11    → u32 bits [26:16] (hw2 bits [10:0])
        // Total width: 1 + 1 + 1 + 10 + 11 = 24 bits.
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 29, width: 1 },
            BitRange { lsb: 27, width: 1 },
            BitRange { lsb: 0, width: 10 },
            BitRange { lsb: 16, width: 11 },
        ],
    }],
};

const BL_OPERANDS: &[OperandDef] = &[OperandDef {
    name: "encoded_imm",
    // 24 bits: any value in [0, 0xFF_FFFF] is a valid wire pattern.
    // The runner will drive the full range through proptest.
    kind: OperandKind::Immediate {
        min: 0,
        max: 0xFF_FFFF,
    },
}];

const BL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "LR == (pre_pc + 4) | 1",
        check: PropertyCheck::Custom(prop_bl_lr),
    },
    Property {
        name: "PC == (pre_pc + 4) + signed_branch_offset",
        check: PropertyCheck::Custom(prop_bl_pc),
    },
    Property {
        name: "APSR flags unchanged",
        check: PropertyCheck::Custom(prop_bl_flags_unchanged),
    },
];

/// RP2350 Thumb-2 `BL label` (T1 encoding) specification.
///
/// See the section comment above for the encoding layout and the
/// rationale for expressing `I1 = !(J1 XOR S)` / `I2 = !(J2 XOR S)` in
/// the property check rather than in the bit-field layout.
pub const BL: InstructionSpec<CpuState> = InstructionSpec {
    name: "BL (Thumb-2, T1)",
    encoding: BL_ENCODING,
    operands: BL_OPERANDS,
    setup: setup_bl,
    execute: execute_bl,
    properties: BL_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Hand-computed fixture table for `bl_offset_from_encoded`
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Phase S-2 Step 68 — Thumb-16 Branch family (BX, BLX, B uncond, B<cond>)
// ---------------------------------------------------------------------------
//
// Direct branches that write PC unconditionally (or, for B<cond>, fall
// through to PC + 2 when the condition fails).  Encoding-identical
// between Cortex-M0+ and M33 — ported from soc/rp2040/src/isa_spec/branch.rs.
//
// | Mnemonic | Base   | Operation                                       |
// |----------|--------|-------------------------------------------------|
// | BX  Rm   | 0x4700 | PC = Rm & !1                                    |
// | BLX Rm   | 0x4780 | LR = (pre.PC + 2) | 1; PC = Rm & !1             |
// | B uncond | 0xE000 | PC = pre.PC + 4 + sign_extend(imm11, 11) * 2    |
// | B<cond>  | 0xD000 | taken: PC = pre.PC + 4 + sext(imm8) * 2,        |
// |          |        | else  : PC = pre.PC + 2                         |
//
// BX/BLX seed `Rm` so the OR-with-1 result avoids the EXC_RETURN range
// (upper 28 bits all-ones); `init_Rm_seed ∈ 0..=0x3FFF_FFFE`.

const BRANCH_RM_OP_RM: usize = 0;
const BRANCH_RM_OP_INIT: usize = 1;

const BX_FIELDS: &[OperandField] = &[OperandField {
    name: "Rm",
    bits: &[BitRange { lsb: 3, width: 4 }],
}];

const BX_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rm_seed",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0x3FFF_FFFE,
        },
    },
];

fn setup_bx_blx(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rm = ops[BRANCH_RM_OP_RM] as usize;
    let init_seed = ops[BRANCH_RM_OP_INIT] as u32;
    state.reg.r[rm] = init_seed | 1;
}

fn prop_bx_pc_target(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[BRANCH_RM_OP_RM] as usize;
    let expected = pre.reg.r[rm] & !1;
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BX PC != Rm & !1"))
    }
}

const BX_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC == Rm & !1",
        check: PropertyCheck::Custom(prop_bx_pc_target),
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

pub const BX: InstructionSpec<CpuState> = InstructionSpec {
    name: "BX (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_4700,
        width: 2,
        operand_fields: BX_FIELDS,
    },
    operands: BX_OPERANDS,
    setup: setup_bx_blx,
    execute: execute_thumb16,
    properties: BX_PROPERTIES,
};

fn prop_blx_lr(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    let expected = pre.reg.pc.wrapping_add(2) | 1;
    if post.reg.lr == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BLX LR != (pre.PC + 2) | 1"))
    }
}

fn prop_blx_pc_target(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[BRANCH_RM_OP_RM] as usize;
    let expected = pre.reg.r[rm] & !1;
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BLX PC != Rm & !1"))
    }
}

const BLX_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC == Rm & !1",
        check: PropertyCheck::Custom(prop_blx_pc_target),
    },
    Property {
        name: "LR == (pre.PC + 2) | 1",
        check: PropertyCheck::Custom(prop_blx_lr),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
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

pub const BLX: InstructionSpec<CpuState> = InstructionSpec {
    name: "BLX (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_4780,
        width: 2,
        operand_fields: BX_FIELDS,
    },
    operands: BX_OPERANDS,
    setup: setup_bx_blx,
    execute: execute_thumb16,
    properties: BLX_PROPERTIES,
};

// === B (unconditional, T2) ===

const B_UNCOND_OP_IMM11: usize = 0;

const B_UNCOND_FIELDS: &[OperandField] = &[OperandField {
    name: "imm11",
    bits: &[BitRange { lsb: 0, width: 11 }],
}];

const B_UNCOND_OPERANDS: &[OperandDef] = &[OperandDef {
    name: "imm11",
    kind: OperandKind::Immediate { min: 0, max: 0x7FF },
}];

fn setup_b_uncond(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn sign_extend_to_u32(value: u32, bits: u32) -> u32 {
    let shift = 32 - bits;
    (((value << shift) as i32) >> shift) as u32
}

fn prop_b_uncond_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let imm11 = ops[B_UNCOND_OP_IMM11] as u32;
    let offset = sign_extend_to_u32(imm11, 11) << 1;
    let expected = pre.reg.pc.wrapping_add(4).wrapping_add(offset);
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "B uncond PC != pre.PC + 4 + sign_extend(imm11, 11) * 2",
        ))
    }
}

const B_UNCOND_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC == pre.PC + 4 + sign_extend(imm11, 11) * 2",
        check: PropertyCheck::Custom(prop_b_uncond_pc),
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

pub const B_UNCOND: InstructionSpec<CpuState> = InstructionSpec {
    name: "B (Thumb-16, T2 unconditional)",
    encoding: Encoding {
        base: 0x0000_E000,
        width: 2,
        operand_fields: B_UNCOND_FIELDS,
    },
    operands: B_UNCOND_OPERANDS,
    setup: setup_b_uncond,
    execute: execute_thumb16,
    properties: B_UNCOND_PROPERTIES,
};

// === B<cond> (T1 conditional) ===

const B_COND_OP_COND: usize = 0;
const B_COND_OP_IMM8: usize = 1;
const B_COND_OP_INIT_N: usize = 2;
const B_COND_OP_INIT_Z: usize = 3;
const B_COND_OP_INIT_C: usize = 4;
const B_COND_OP_INIT_V: usize = 5;

const B_COND_FIELDS: &[OperandField] = &[
    OperandField {
        name: "cond",
        bits: &[BitRange { lsb: 8, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const B_COND_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "cond",
        kind: OperandKind::Immediate { min: 0, max: 13 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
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

fn setup_b_cond(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.apsr.n = ops[B_COND_OP_INIT_N] != 0;
    state.reg.apsr.z = ops[B_COND_OP_INIT_Z] != 0;
    state.reg.apsr.c = ops[B_COND_OP_INIT_C] != 0;
    state.reg.apsr.v = ops[B_COND_OP_INIT_V] != 0;
}

fn prop_b_cond_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let cond = ops[B_COND_OP_COND] as u8;
    let imm8 = ops[B_COND_OP_IMM8] as u32;
    let taken = eval_cond_b(cond, &pre.reg.apsr);
    let expected = if taken {
        let offset = sign_extend_to_u32(imm8, 8) << 1;
        pre.reg.pc.wrapping_add(4).wrapping_add(offset)
    } else {
        pre.reg.pc.wrapping_add(2)
    };
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "B<cond> PC mismatch (taken/not-taken target)",
        ))
    }
}

const B_COND_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC matches taken/not-taken target",
        check: PropertyCheck::Custom(prop_b_cond_pc),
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

pub const B_COND: InstructionSpec<CpuState> = InstructionSpec {
    name: "B<cond> (Thumb-16, T1)",
    encoding: Encoding {
        base: 0x0000_D000,
        width: 2,
        operand_fields: B_COND_FIELDS,
    },
    operands: B_COND_OPERANDS,
    setup: setup_b_cond,
    execute: execute_thumb16,
    properties: B_COND_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 77 — Compare and Branch on Zero (CBZ / CBNZ)
// ---------------------------------------------------------------------------
//
// M3+/M33 only — not part of ARMv6-M (Cortex-M0+/RP2040).
//
// Encoding: `1011 op0 i 1 imm5[4:0] Rn[2:0]`
// | Mnemonic | Base   | op (bit 11) | i (bit 9) | imm5 (bits 7:3)        |
// |----------|--------|-------------|-----------|------------------------|
// | CBZ      | 0xB100 | 0           | 1 bit     | 5 bits                 |
// | CBNZ     | 0xB900 | 1           | 1 bit     | 5 bits                 |
//
// Operation:
//   target = architectural_pc + ZeroExtend(i:imm5:0, 7)
//          = (PC + 4) + (imm6 * 2)
//   PC = if (op == 0 && Rn == 0) || (op == 1 && Rn != 0) { target }
//        else                                            { PC + 2 }
//
// CBZ/CBNZ are forward-only branches. They never modify any flag.
// Operand layout: `[Rn (encoded), imm6 (encoded), init_Rn (env, u32)]`.

const CBZ_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "imm6",
        bits: &[
            BitRange { lsb: 9, width: 1 }, // i bit (high bit of imm6)
            BitRange { lsb: 3, width: 5 }, // imm5 (low 5 bits of imm6)
        ],
    },
];

const CBZ_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm6",
        kind: OperandKind::Immediate { min: 0, max: 0x3F },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_cbz_cbnz(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[2] as u32;
}

fn cbz_target(pre: &CpuState, ops: &[u64]) -> u32 {
    let imm6 = ops[1] as u32;
    let offset = imm6 << 1;
    pre.reg.pc.wrapping_add(4).wrapping_add(offset)
}

fn prop_cbz_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let taken = pre.reg.r[rn] == 0;
    let expected = if taken {
        cbz_target(pre, ops)
    } else {
        pre.reg.pc.wrapping_add(2)
    };
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CBZ PC mismatch (taken iff Rn == 0)"))
    }
}

fn prop_cbnz_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let taken = pre.reg.r[rn] != 0;
    let expected = if taken {
        cbz_target(pre, ops)
    } else {
        pre.reg.pc.wrapping_add(2)
    };
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CBNZ PC mismatch (taken iff Rn != 0)"))
    }
}

const CBZ_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC matches taken/not-taken target (Rn == 0)",
        check: PropertyCheck::Custom(prop_cbz_pc),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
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

const CBNZ_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC matches taken/not-taken target (Rn != 0)",
        check: PropertyCheck::Custom(prop_cbnz_pc),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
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

pub const CBZ: InstructionSpec<CpuState> = InstructionSpec {
    name: "CBZ (Thumb-16, M33+)",
    encoding: Encoding {
        base: 0x0000_B100,
        width: 2,
        operand_fields: CBZ_FIELDS,
    },
    operands: CBZ_OPERANDS,
    setup: setup_cbz_cbnz,
    execute: execute_thumb16,
    properties: CBZ_PROPERTIES,
};

pub const CBNZ: InstructionSpec<CpuState> = InstructionSpec {
    name: "CBNZ (Thumb-16, M33+)",
    encoding: Encoding {
        base: 0x0000_B900,
        width: 2,
        operand_fields: CBZ_FIELDS,
    },
    operands: CBZ_OPERANDS,
    setup: setup_cbz_cbnz,
    execute: execute_thumb16,
    properties: CBNZ_PROPERTIES,
};
#[cfg(test)]
mod bl_fixture_tests {
    use super::bl_offset_from_encoded;

    /// Canonical `(encoded, expected_offset)` pairs derived by hand from
    /// ARMv8-M ARM A7.7.18 without going through the reference decoder's
    /// own sign-extension code. If the shared ARM ARM formula were
    /// misread, both the decoder and `bl_offset_from_encoded` would drift
    /// together; this table pins them to a ground truth that neither
    /// side computed.
    ///
    /// Each row's derivation is spelled out in the inline comment so a
    /// reviewer can audit it without re-running the formula.
    #[test]
    fn bl_offset_from_encoded_canonical_cases() {
        // Case 1: offset = 0 (branch to "next instruction" = pc + 4).
        //   imm25 = 0, so S=0 I1=0 I2=0 imm10=0 imm11=0.
        //   I1 = !(J1 ^ S) = 0  →  J1 = 1 (since S = 0, J1 XOR 0 must be 1).
        //   I2 = 0                →  J2 = 1.
        //   encoded = (S<<23) | (J1<<22) | (J2<<21) | (imm10<<11) | imm11
        //           = 0 | 0x400000 | 0x200000 | 0 | 0 = 0x600000
        assert_eq!(bl_offset_from_encoded(0x60_0000), 0);

        // Case 2: offset = +4 bytes.
        //   imm25 = 4 = bit 2 set  →  bit 1 of imm11 set (imm25 = imm11 << 1).
        //   S=0 I1=0 I2=0 imm10=0 imm11=0x002
        //   J1 = 1, J2 = 1 (same reasoning as Case 1)
        //   encoded = 0 | 0x400000 | 0x200000 | 0 | 0x002 = 0x600002
        assert_eq!(bl_offset_from_encoded(0x60_0002), 4);

        // Case 3: offset = -2 bytes (branch backward by one Thumb halfword).
        //   imm25 = -2 = 0x1FF_FFFE in 25-bit two's complement.
        //   S=1 I1=1 I2=1 imm10=0x3FF imm11=0x7FF
        //   J1 = !(1^1) ^ ... wait, J1 = !I1 XOR S = !1 XOR 1 = 0 XOR 1 = 1.
        //   J2 = 1 similarly.
        //   encoded = 0x800000 | 0x400000 | 0x200000 | (0x3FF<<11) | 0x7FF
        //           = 0x800000 | 0x400000 | 0x200000 | 0x1FF800 | 0x7FF
        //           = 0xFFFFFF
        assert_eq!(bl_offset_from_encoded(0xFF_FFFF), -2);

        // Case 4: offset = max positive = +16_777_214 (2^24 - 2).
        //   imm25 = 0x00_FFFFFE. Bit 24 = 0 (S=0), bits 23-22 = 11 (I1=I2=1),
        //   imm10 = 0x3FF, imm11 = 0x7FF, bit 0 = 0.
        //   J1 = !I1 XOR S = !1 XOR 0 = 0, J2 = 0.
        //   encoded = 0 | 0 | 0 | (0x3FF<<11) | 0x7FF = 0x1FFFFF
        assert_eq!(bl_offset_from_encoded(0x1F_FFFF), 16_777_214);

        // Case 5: offset = min negative = -16_777_216 (-2^24).
        //   imm25 = 0x0100_0000. Bit 24 = 1 (S=1), bits 23-22 = 00 (I1=I2=0),
        //   imm10 = 0, imm11 = 0, bit 0 = 0.
        //   J1 = !I1 XOR S = !0 XOR 1 = 1 XOR 1 = 0, J2 = 0.
        //   encoded = (1<<23) | 0 | 0 | 0 | 0 = 0x800000
        assert_eq!(bl_offset_from_encoded(0x80_0000), -16_777_216);
    }
}

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB16_BRANCH_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&BL),
    // Branches — BX/BLX restrict Rm to low registers and seed Rm
    // pre-state to a Thumb-aligned target inside SRAM (mirrors rp2040).
    match_entry_annotated(
        &BX,
        &[
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" },
            CoverageGapReason::SeededThumbTarget {
                operand: "init_Rm_seed",
            },
        ],
    ),
    match_entry_annotated(
        &BLX,
        &[
            CoverageGapReason::RegisterDomainNarrowing { operand: "Rm" },
            CoverageGapReason::SeededThumbTarget {
                operand: "init_Rm_seed",
            },
        ],
    ),
    match_entry(&B_UNCOND),
    match_entry(&B_COND),
    match_entry(&CBZ),
    match_entry(&CBNZ),
];
