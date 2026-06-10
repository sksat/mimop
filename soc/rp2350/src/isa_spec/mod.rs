//! RP2350 Thumb-16/32 instruction spec module (DESIGN.md §13.7 / §17 B).
//!
//! Split into family submodules (Phase S-2 spec authoring; see the
//! `thumb16_*` / `thumb32_*` `mod` list below). Every spec is re-exported
//! flat via `pub use family::*`, so the public paths
//! (`essiun_rp2350::isa_spec::ADDS_REG3`, ...) are independent of the
//! module layout.
//!
//! Shared scaffolding lives here in the parent module and is reached by
//! submodules via `use super::*`:
//! - `FLAG_*` APSR flag IDs and the `T32_REG_NO_SP` operand domain
//! - branch helpers (`bl_offset_from_encoded`, `eval_cond_b`,
//!   `prop_branch_*`, `prop_lr_unchanged`, `prop_inactive_sp_unchanged`)
//! - reg2/reg3 encoding scaffolding (`REG2_*`/`REG3_*`, `setup_reg2/reg3`)
//! - the `execute_thumb16` execute adapter (used by 16- and 32-bit specs)
//!
//! The `UXTB` spec below remains in this file as the original Phase S-0
//! hand-coded sample (the simplest non-trivial Thumb-16 instruction:
//! register-to-register zero extension, no flag update, no bus access).
//! Encoding (Thumb-16 T1): `1011 0010 11 Rm Rd` = `0xB2C0 | (Rm << 3) | Rd`.

use essiun_core::bus::{BusAccessor, MockBus};
use essiun_core::isa_spec::matcher::{
    CoverageGapReason, MatchEntry, match_entry, match_entry_annotated, match_entry_with_guard,
};
use essiun_core::isa_spec::{
    BitRange, BusProperty, Encoding, InstructionSpec, OperandDef, OperandField, OperandKind,
    PropFailure, Property, PropertyCheck,
};

use crate::cpu::execute::execute_one;
use crate::cpu::state::CpuState;

mod thumb16_alu;
mod thumb16_branch;
mod thumb16_extend_reverse;
mod thumb16_high_reg;
mod thumb16_load_store_imm;
mod thumb16_load_store_reg;
mod thumb16_shift;
mod thumb16_sp_adr;
mod thumb16_stack_multi;
mod thumb16_system_hint;
mod thumb32_barriers;
mod thumb32_branch_hint;
mod thumb32_dataproc_imm;
mod thumb32_dataproc_reg;
mod thumb32_dataproc_shifted;
mod thumb32_load_store_imm;
mod thumb32_load_store_reg;
mod thumb32_load_store_wb;
mod thumb32_shift_imm;
mod thumb32_sysreg;
mod thumb32_wide_misc;

pub use thumb16_alu::*;
pub use thumb16_branch::*;
pub use thumb16_extend_reverse::*;
pub use thumb16_high_reg::*;
pub use thumb16_load_store_imm::*;
pub use thumb16_load_store_reg::*;
pub use thumb16_shift::*;
pub use thumb16_sp_adr::*;
pub use thumb16_stack_multi::*;
pub use thumb16_system_hint::*;
pub use thumb32_barriers::*;
pub use thumb32_branch_hint::*;
pub use thumb32_dataproc_imm::*;
pub use thumb32_dataproc_reg::*;
pub use thumb32_dataproc_shifted::*;
pub use thumb32_load_store_imm::*;
pub use thumb32_load_store_reg::*;
pub use thumb32_load_store_wb::*;
pub use thumb32_shift_imm::*;
pub use thumb32_sysreg::*;
pub use thumb32_wide_misc::*;
// ---------------------------------------------------------------------------
// Setup / execute adapters
// ---------------------------------------------------------------------------

/// `operands` layout:
/// - `[0]` Rd (encoded, 3 bits)
/// - `[1]` Rm (encoded, 3 bits)
/// - `[2]` initial Rm value (env, u32)
///
/// # Runner contract
///
/// Before `setup`, the runner has set `state.reg.pc` to MockBus base,
/// `state.reg.sp_main` to a valid SP, `state.reg.it_state = 0` (see
/// DESIGN.md §13.7 Exclusion K), and `bus.load`-ed the encoded UXTB
/// instruction word at `state.reg.pc`. `setup` only writes the
/// environment operand (`init_Rm`) into the register file.
fn setup_uxtb(state: &mut CpuState, _bus: &mut MockBus, operands: &[u64]) {
    let rm = operands[1] as usize;
    let init_rm = operands[2] as u32;
    state.reg.r[rm] = init_rm;
}

/// Run the real RP2350 execute_one with MockBus and unit context.
fn execute_uxtb(state: &mut CpuState, bus: &mut MockBus) {
    execute_one(state, bus, &()).expect("execute_one should succeed on well-formed UXTB");
}

// ---------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------

fn prop_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rm = ops[1] as usize;
    let expected = pre.reg.r[rm] & 0xFF;
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "UXTB result is not zero-extended low byte",
        ))
    }
}

/// UXTB must not modify any APSR flag. Check N/Z/C/V/Q/GE equality.
fn prop_flags_unchanged(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if pre.reg.apsr == post.reg.apsr {
        Ok(())
    } else {
        Err(PropFailure::new("UXTB modified APSR (should be unchanged)"))
    }
}

// ---------------------------------------------------------------------------
// The spec
// ---------------------------------------------------------------------------

const UXTB_ENCODING: Encoding = Encoding {
    // UXTB Rd, Rm (Thumb-16 T1): 1011 0010 11 Rm Rd → 0xB2C0 base
    base: 0x0000_B2C0,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const UXTB_OPERANDS: &[OperandDef] = &[
    // Encoded
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    // Environment
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const UXTB_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rm & 0xFF",
        check: PropertyCheck::Custom(prop_result),
    },
    Property {
        name: "APSR flags unchanged",
        check: PropertyCheck::Custom(prop_flags_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// RP2350 Thumb-16 `UXTB Rd, Rm` specification.
pub const UXTB: InstructionSpec<CpuState> = InstructionSpec {
    name: "UXTB (Thumb-16)",
    encoding: UXTB_ENCODING,
    operands: UXTB_OPERANDS,
    setup: setup_uxtb,
    execute: execute_uxtb,
    properties: UXTB_PROPERTIES,
};

// ===========================================================================
// Phase S-2 Step 48 — RP2350 Thumb-16 base ALU specs (5 specs)
// ===========================================================================
//
// Ports the RP2040 reg3/reg2 spec scaffolding plus the five canonical
// Thumb-16 base ALU instructions. Encoding is identical between
// Cortex-M0+ and Cortex-M33's Thumb-16 base subset, so the
// machine-readable layout matches RP2040 verbatim. The specs target
// `crate::cpu::state::CpuState` (RP2350-side type with its own M33-
// specific fields like BASEPRI, but matching shape for r/sp/pc/apsr).

use essiun_core::isa_spec::bv::{add_with_carry_u32, nz_u32};

const FLAG_N: u8 = 0;
const FLAG_Z: u8 = 1;
const FLAG_C: u8 = 2;
const FLAG_V: u8 = 3;

/// ARM T32 general-register domain: {R0..R12, LR}. SP (UNPREDICTABLE for
/// SDIV/UDIV-style data ops) and PC (above max) excluded; LR is
/// architecturally valid and included so the runner exercises it.
const T32_REG_NO_SP: OperandKind = OperandKind::RegisterExcluding {
    max: 14,
    excluded_mask: 1 << 13,
};

// === Shared branch-family helpers (used by thumb16_branch, thumb32_branch_hint,
// === and the SP/PC-relative families) ===

/// Semantic reference: given the raw `S:J1:J2:imm10:imm11` bit pattern
/// (MSB-first, 24 bits) that the hardware will see on the wire, return
/// the architectural branch offset in bytes (signed, i32).
///
/// Mirrors the formula in `cpu::decode::decode` for BL T1, line 755-764.
/// Keeping it here (in the spec) rather than reusing the decoder ensures
/// the property check is independent of the decoder: if the decoder's
/// sign-extension formula drifts in a copy-paste mutation, the property
/// still computes the spec-correct reference and surfaces the mismatch.
///
/// **Note**: this independence is limited to copy-paste / mutation drift;
/// a conceptual error in the shared ARM ARM formula (`I1 = !(J1 XOR S)`,
/// sign-extend 25 bits) would fool both sides symmetrically. The hand-
/// computed fixture table in the unit tests below guards against that
/// by pinning 5 canonical `(encoded → offset)` pairs derived directly
/// from ARMv8-M ARM A7.7.18 without going through either formula.
const fn bl_offset_from_encoded(encoded: u32) -> i32 {
    let s = (encoded >> 23) & 1;
    let j1 = (encoded >> 22) & 1;
    let j2 = (encoded >> 21) & 1;
    let imm10 = (encoded >> 11) & 0x3FF;
    let imm11 = encoded & 0x7FF;
    let i1 = (!(j1 ^ s)) & 1;
    let i2 = (!(j2 ^ s)) & 1;
    // imm25 = S:I1:I2:imm10:imm11:'0'
    let imm25 = (s << 24) | (i1 << 23) | (i2 << 22) | (imm10 << 12) | (imm11 << 1);
    // Sign-extend 25 bits to i32.
    let shift = 32 - 25;
    ((imm25 << shift) as i32) >> shift
}

fn prop_branch_all_gpr_unchanged(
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

fn prop_branch_sp_both_banks_unchanged(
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

fn eval_cond_b(cond: u8, apsr: &crate::cpu::state::Apsr) -> bool {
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

fn prop_lr_unchanged(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if pre.reg.lr == post.reg.lr {
        Ok(())
    } else {
        Err(PropFailure::new("LR must be unchanged"))
    }
}

fn prop_inactive_sp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let active_is_msp =
        pre.reg.mode == crate::cpu::state::ExecMode::Handler || pre.reg.control & 0x02 == 0;
    if active_is_msp {
        if pre.reg.sp_process != post.reg.sp_process {
            return Err(PropFailure::new(
                "must not change inactive SP_process when MSP is active",
            ));
        }
    } else if pre.reg.sp_main != post.reg.sp_main {
        return Err(PropFailure::new(
            "must not change inactive SP_main when PSP is active",
        ));
    }
    Ok(())
}

// === Shared 3-register encoding fields/operands (ADDS/SUBS reg3) ===

const REG3_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 6, width: 3 }],
    },
];

const REG3_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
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

fn setup_reg3(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    state.reg.r[rn] = ops[3] as u32;
    state.reg.r[rm] = ops[4] as u32;
}

// === Shared 2-register encoding fields/operands (ANDS/ORRS/EORS) ===

const REG2_RDN_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rdn",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
];

const REG2_RDN_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rdn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "init_Rdn",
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

fn setup_reg2(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    state.reg.r[rdn] = ops[2] as u32;
    state.reg.r[rm] = ops[3] as u32;
}

fn execute_thumb16(state: &mut CpuState, bus: &mut MockBus) {
    execute_one(state, bus, &()).expect("execute_one should succeed on well-formed Thumb-16");
}

/// Fold the standard Thumb-16 `InstructionSpec` literal into one line.
///
/// Mirrors the rp2040 `reg2_spec!`/`reg3_spec!` precedent but takes the
/// setup fn as a parameter so every width-2 / `execute_thumb16` spec can
/// use it. Display name, base, FIELDS/OPERANDS/PROPERTIES consts and the
/// setup fn are passed through unchanged, so the generated spec is
/// field-for-field identical to the literal it replaces.
macro_rules! thumb16_spec {
    ($name:ident, $display:expr, $base:expr, $fields:ident, $operands:ident, $setup:ident, $properties:ident) => {
        pub const $name: InstructionSpec<CpuState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base,
                width: 2,
                operand_fields: $fields,
            },
            operands: $operands,
            setup: $setup,
            execute: execute_thumb16,
            properties: $properties,
        };
    };
}
pub(super) use thumb16_spec;

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const PARENT_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[match_entry(&UXTB)];

/// Every family `MATCH_ENTRIES` slice, in module order. Tests flatten this
/// to recover the full RP2350 match set; family co-location keeps spec and
/// wiring in the same file.
pub const RP2350_MATCH_ENTRY_FAMILIES: &[&[MatchEntry<CpuState>]] = &[
    thumb16_shift::THUMB16_SHIFT_MATCH_ENTRIES,
    thumb16_system_hint::THUMB16_SYSTEM_HINT_MATCH_ENTRIES,
    thumb16_alu::THUMB16_ALU_MATCH_ENTRIES,
    thumb16_extend_reverse::THUMB16_EXTEND_REVERSE_MATCH_ENTRIES,
    thumb16_load_store_imm::THUMB16_LOAD_STORE_IMM_MATCH_ENTRIES,
    thumb16_sp_adr::THUMB16_SP_ADR_MATCH_ENTRIES,
    PARENT_MATCH_ENTRIES,
    thumb16_branch::THUMB16_BRANCH_MATCH_ENTRIES,
    thumb16_stack_multi::THUMB16_STACK_MULTI_MATCH_ENTRIES,
    thumb32_barriers::THUMB32_BARRIERS_MATCH_ENTRIES,
    thumb16_high_reg::THUMB16_HIGH_REG_MATCH_ENTRIES,
    thumb16_load_store_reg::THUMB16_LOAD_STORE_REG_MATCH_ENTRIES,
    thumb32_wide_misc::THUMB32_WIDE_MISC_MATCH_ENTRIES,
    thumb32_branch_hint::THUMB32_BRANCH_HINT_MATCH_ENTRIES,
    thumb32_sysreg::THUMB32_SYSREG_MATCH_ENTRIES,
    thumb32_dataproc_reg::THUMB32_DATAPROC_REG_MATCH_ENTRIES,
    thumb32_load_store_imm::THUMB32_LOAD_STORE_IMM_MATCH_ENTRIES,
    thumb32_dataproc_imm::THUMB32_DATAPROC_IMM_MATCH_ENTRIES,
    thumb32_load_store_reg::THUMB32_LOAD_STORE_REG_MATCH_ENTRIES,
    thumb32_load_store_wb::THUMB32_LOAD_STORE_WB_MATCH_ENTRIES,
    thumb32_shift_imm::THUMB32_SHIFT_IMM_MATCH_ENTRIES,
    thumb32_dataproc_shifted::THUMB32_DATAPROC_SHIFTED_MATCH_ENTRIES,
];
