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
