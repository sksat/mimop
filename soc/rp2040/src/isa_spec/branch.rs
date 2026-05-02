use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 23 — Thumb-16 Branch family (BX, BLX, B uncond)
// ---------------------------------------------------------------------------
//
// Three direct-branch instructions sharing the property that they
// write PC unconditionally (no `PC += 2` fallthrough). The framework
// uses Custom properties to compute the expected PC target from
// operands; the existing `PcAdvanceBytes` typed variant doesn't fit.
//
// | Mnemonic    | Base   | Operation                                      |
// |-------------|--------|------------------------------------------------|
// | BX  Rm      | 0x4700 | PC = Rm & !1                                   |
// | BLX Rm      | 0x4780 | LR = (pre.PC + 2) | 1; PC = Rm & !1            |
// | B uncond    | 0xE000 | PC = pre.PC + 4 + sign_extend(imm11, 11) * 2   |
//
// # Interworking
//
// ARMv6-M requires BX/BLX target addresses to have bit 0 set (Thumb
// mode); a clear bit 0 raises a UsageFault on architectures that
// support it. The current execute_one models neither the fault nor
// the EXC_RETURN sentinel for non-Handler-mode BX (see exception.rs
// for the sentinel range 0xFFFFFFF0..=0xFFFFFFFF). The spec
// constrains the seeded `Rm` value to:
//   - never land in EXC_RETURN range (upper 28 bits all-ones)
//   - always have bit 0 set (valid Thumb address)
// This keeps the spec aligned with the implemented behavior. A
// fault-aware spec is deferred until execute models interworking
// faults explicitly.
//
// # Operand domains
//
// - BX / BLX: `Rm` ∈ r0..=r12 (skip SP=r13, LR=r14, PC=r15 for the
//   same reasons as high_reg.rs); `init_Rm_seed` ∈ 0..=0x3FFF_FFFE,
//   then `state.r[rm] = init_Rm_seed | 1` so the post-shift Thumb
//   bit is set without ever producing an EXC_RETURN value (bit 31
//   stays clear).
// - B uncond: 11-bit raw immediate, full domain 0..=0x7FF. The
//   decoder sign-extends and shifts; the runner assembles the raw
//   bits at lsb=0 in the encoding.

// === BX Rm ===
//
// Encoding: `0100 0111 0 Rm[3:0] 000` → base 0x4700, Rm at lsb=3.
// PC = state.r[rm] & !1. No flag, GPR, SP, or LR write.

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
    // Force bit 0 set (interworking Thumb bit). Seeded value is bounded
    // to 0..=0x3FFF_FFFE so OR-ing 1 stays well below the EXC_RETURN
    // range (0xFFFFFFF0..=0xFFFFFFFF).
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

fn prop_lr_unchanged(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if pre.reg.lr == post.reg.lr {
        Ok(())
    } else {
        Err(PropFailure::new("LR must not change"))
    }
}

fn prop_sp_both_banks_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.sp_main == post.reg.sp_main && pre.reg.sp_process == post.reg.sp_process {
        Ok(())
    } else {
        Err(PropFailure::new("SP must not change (either bank)"))
    }
}

fn prop_all_gpr_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.r != post.reg.r {
        Err(PropFailure::new("branch must not modify any GPR (r0..r12)"))
    } else {
        Ok(())
    }
}

const BX_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC == Rm & !1",
        check: PropertyCheck::Custom(prop_bx_pc_target),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_all_gpr_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sp_both_banks_unchanged),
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

// === BLX Rm ===
//
// Encoding: `0100 0111 1 Rm[3:0] 000` → base 0x4780.
// LR = (pre.PC + 2) | 1; PC = Rm & !1. No flag write.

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
        check: PropertyCheck::Custom(prop_all_gpr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sp_both_banks_unchanged),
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
        operand_fields: BX_FIELDS, // identical Rm[6:3] layout
    },
    operands: BX_OPERANDS,
    setup: setup_bx_blx,
    execute: execute_thumb16,
    properties: BLX_PROPERTIES,
};

// === B (unconditional, T2 encoding) ===
//
// Encoding: `1110 0 imm11[10:0]` → base 0xE000.
// PC = pre.PC + 4 + sign_extend(imm11, 11) * 2.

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

/// Sign-extend an N-bit value to i32 then to u32. Mirrors the helper
/// used by `cpu::decode`'s branch decoder.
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
        check: PropertyCheck::Custom(prop_all_gpr_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sp_both_banks_unchanged),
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
//
// Encoding: `1101 cond[3:0] imm8[7:0]` → base 0xD000.
// cond ∈ 0..=13 (the 14 standard ARM condition codes; cond=14 (AL) is
// permanently undefined in this slot, cond=15 (NV) decodes to SVC).
//
// Operation:
//   taken = eval_condition(cond, pre.apsr)
//   PC    = if taken { pre.PC + 4 + sign_extend(imm8, 8) * 2 }
//           else      { pre.PC + 2 }
//
// Env operands `init_{n,z,c,v}` drive APSR pre-state across both
// polarities so the condition evaluation is exercised in both
// taken-yes and taken-no branches.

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

/// Mirrors the truth table in `cpu::execute::eval_condition` so the
/// spec stays honest about each condition's APSR predicate.
fn eval_cond(cond: u8, apsr: &crate::cpu::state::Apsr) -> bool {
    match cond {
        0b0000 => apsr.z,
        0b0001 => !apsr.z,
        0b0010 => apsr.c,
        0b0011 => !apsr.c,
        0b0100 => apsr.n,
        0b0101 => !apsr.n,
        0b0110 => apsr.v,
        0b0111 => !apsr.v,
        0b1000 => apsr.c && !apsr.z,
        0b1001 => !apsr.c || apsr.z,
        0b1010 => apsr.n == apsr.v,
        0b1011 => apsr.n != apsr.v,
        0b1100 => !apsr.z && (apsr.n == apsr.v),
        0b1101 => apsr.z || (apsr.n != apsr.v),
        _ => unreachable!("cond ∈ [0, 13]"),
    }
}

fn prop_b_cond_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let cond = ops[B_COND_OP_COND] as u8;
    let imm8 = ops[B_COND_OP_IMM8] as u32;
    let taken = eval_cond(cond, &pre.reg.apsr);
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
        check: PropertyCheck::Custom(prop_all_gpr_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sp_both_banks_unchanged),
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

// === BL label (Thumb-2, T1) ===
//
// Ported from soc/rp2350/src/isa_spec.rs. Encoding:
//   hw1: 11110 S imm10        (bits [15:11]=11110, bit [10]=S, [9:0]=imm10)
//   hw2: 11 J1 1 J2 imm11     (bits [15:14]=11, bit [13]=J1, bit [12]=1
//                              (distinguishes BL from B.W T4),
//                              bit [11]=J2, [10:0]=imm11)
//
// In the u32 word `(hw2 << 16) | hw1`:
//   base = 0xD000_F000 (all variable bits zero)
//
// Operation:
//   LR = (pre.PC + 4) | 1
//   PC = pre.PC + 4 + sign_extend25(S:I1:I2:imm10:imm11:'0')
//   where I1 = !(J1 XOR S), I2 = !(J2 XOR S).
//
// The single 24-bit operand is the raw on-the-wire `S:J1:J2:imm10:imm11`
// pattern. The property mirrors the decoder's offset formula.

/// Reference: raw `S:J1:J2:imm10:imm11` (24-bit MSB-first) → signed
/// branch offset in bytes. Mirrors the formula in cpu::decode for BL T1.
const fn bl_offset_from_encoded(encoded: u32) -> i32 {
    let s = (encoded >> 23) & 1;
    let j1 = (encoded >> 22) & 1;
    let j2 = (encoded >> 21) & 1;
    let imm10 = (encoded >> 11) & 0x3FF;
    let imm11 = encoded & 0x7FF;
    let i1 = (!(j1 ^ s)) & 1;
    let i2 = (!(j2 ^ s)) & 1;
    let imm25 = (s << 24) | (i1 << 23) | (i2 << 22) | (imm10 << 12) | (imm11 << 1);
    let shift = 32 - 25;
    ((imm25 << shift) as i32) >> shift
}

fn setup_bl(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_bl_lr(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    let expected = pre.reg.pc.wrapping_add(4) | 1;
    if post.reg.lr == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BL LR != (pre.PC + 4) | 1 (link to next Thumb instruction)",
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

const BL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC == pre.PC + 4 + sign_extend25(S:I1:I2:imm10:imm11:0)",
        check: PropertyCheck::Custom(prop_bl_pc),
    },
    Property {
        name: "LR == (pre.PC + 4) | 1",
        check: PropertyCheck::Custom(prop_bl_lr),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_all_gpr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sp_both_banks_unchanged),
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

pub const BL: InstructionSpec<CpuState> = InstructionSpec {
    name: "BL (Thumb-2, T1)",
    encoding: Encoding {
        base: 0xD000_F000,
        width: 4,
        // 24-bit operand `S:J1:J2:imm10:imm11` distributed MSB-first
        // across five slices of the u32 instruction word:
        //   v[23]    = S      → u32 bit 10 (hw1 bit 10)
        //   v[22]    = J1     → u32 bit 29 (hw2 bit 13)
        //   v[21]    = J2     → u32 bit 27 (hw2 bit 11)
        //   v[20:11] = imm10  → u32 bits [9:0]  (hw1 bits [9:0])
        //   v[10:0]  = imm11  → u32 bits [26:16] (hw2 bits [10:0])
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
    setup: setup_bl,
    execute: execute_thumb16,
    properties: BL_PROPERTIES,
};
