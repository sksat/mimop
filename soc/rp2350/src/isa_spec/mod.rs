//! Phase S-0 hand-coded sample: RP2350 Thumb `UXTB Rd, Rm` spec.
//!
//! This file is a Phase S-0 deliverable (DESIGN.md §13.7 / §17 B).
//! UXTB is chosen as the RP2350 sample because it is syntactically the
//! simplest non-trivial Thumb-16 instruction: one register-to-register
//! zero extension, no flag update, no bus access. Its purpose in the
//! paper design is to prove that the same [`InstructionSpec<S>`] IR can
//! express an instruction whose `properties` list is *short* (just
//! "result" and "PC advance"), contrasting with ADDS which has 5 flag
//! properties.
//!
//! Encoding (Thumb-16 T1): `1011 0010 11 Rm Rd` = `0xB2C0 | (Rm << 3) | Rd`.
//!
//! # Phase S-0 status
//!
//! `UXTB` compiles as a `const` and is referenced for type-checking only.
//! The runner is an S-1 deliverable.

use essiun_core::bus::{BusAccessor, MockBus};
use essiun_core::isa_spec::{
    BitRange, BusProperty, Encoding, InstructionSpec, OperandDef, OperandField, OperandKind,
    PropFailure, Property, PropertyCheck,
};

use crate::cpu::execute::execute_one;
use crate::cpu::state::CpuState;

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

// =============================== ADDS reg3 ===============================
//
// Encoding: `0001 100M MMNN NDDD` → 0x1800. Rd, Rn, Rm at bits[2:0],
// bits[5:3], bits[8:6]. Result = Rn + Rm with N/Z/C/V flag updates.

const ADDS_REG3_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rn + Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                pre.reg.r[ops[1] as usize].wrapping_add(pre.reg.r[ops[2] as usize]) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    pre.reg.r[ops[2] as usize],
                    false,
                );
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    pre.reg.r[ops[2] as usize],
                    false,
                );
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C == unsigned_overflow(Rn + Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    pre.reg.r[ops[2] as usize],
                    false,
                )
                .1
            },
        },
    },
    Property {
        name: "V == signed_overflow(Rn + Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    pre.reg.r[ops[2] as usize],
                    false,
                )
                .2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const ADDS_REG3: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS (Thumb-16, 3-register)",
    encoding: Encoding {
        base: 0x0000_1800,
        width: 2,
        operand_fields: REG3_FIELDS,
    },
    operands: REG3_OPERANDS,
    setup: setup_reg3,
    execute: execute_thumb16,
    properties: ADDS_REG3_PROPERTIES,
};

// =============================== SUBS reg3 ===============================
//
// Encoding: 0x1A00. SUBS = AddWithCarry(Rn, !Rm, '1') per ARM ARM
// A8.8.222 — same C/V semantics as ADDS but with NOT(Rm) and carry-in
// '1', so the borrow comes out as ARM's "no-borrow" form.

const SUBS_REG3_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rn - Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                pre.reg.r[ops[1] as usize].wrapping_sub(pre.reg.r[ops[2] as usize]) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    !pre.reg.r[ops[2] as usize],
                    true,
                );
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    !pre.reg.r[ops[2] as usize],
                    true,
                );
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C == !borrow(Rn - Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    !pre.reg.r[ops[2] as usize],
                    true,
                )
                .1
            },
        },
    },
    Property {
        name: "V == signed_overflow(Rn - Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[1] as usize],
                    !pre.reg.r[ops[2] as usize],
                    true,
                )
                .2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const SUBS_REG3: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS (Thumb-16, 3-register)",
    encoding: Encoding {
        base: 0x0000_1A00,
        width: 2,
        operand_fields: REG3_FIELDS,
    },
    operands: REG3_OPERANDS,
    setup: setup_reg3,
    execute: execute_thumb16,
    properties: SUBS_REG3_PROPERTIES,
};

// =============================== ANDS / EORS / ORRS ===============================
//
// 2-register data-processing form: Rdn = Rdn op Rm. N/Z updated from
// result; C/V unchanged (logic ops don't touch carry/overflow flags).

const ANDS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn & Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                (pre.reg.r[ops[0] as usize] & pre.reg.r[ops[1] as usize]) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] & pre.reg.r[ops[1] as usize]).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] & pre.reg.r[ops[1] as usize]).1
            },
        },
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
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const ANDS: InstructionSpec<CpuState> = InstructionSpec {
    name: "ANDS (Thumb-16, 2-register)",
    encoding: Encoding {
        base: 0x0000_4000,
        width: 2,
        operand_fields: REG2_RDN_FIELDS,
    },
    operands: REG2_RDN_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: ANDS_PROPERTIES,
};

const EORS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn ^ Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                (pre.reg.r[ops[0] as usize] ^ pre.reg.r[ops[1] as usize]) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] ^ pre.reg.r[ops[1] as usize]).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] ^ pre.reg.r[ops[1] as usize]).1
            },
        },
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
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const EORS: InstructionSpec<CpuState> = InstructionSpec {
    name: "EORS (Thumb-16, 2-register)",
    encoding: Encoding {
        base: 0x0000_4040,
        width: 2,
        operand_fields: REG2_RDN_FIELDS,
    },
    operands: REG2_RDN_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: EORS_PROPERTIES,
};

const ORRS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn | Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                (pre.reg.r[ops[0] as usize] | pre.reg.r[ops[1] as usize]) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] | pre.reg.r[ops[1] as usize]).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] | pre.reg.r[ops[1] as usize]).1
            },
        },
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
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const ORRS: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORRS (Thumb-16, 2-register)",
    encoding: Encoding {
        base: 0x0000_4300,
        width: 2,
        operand_fields: REG2_RDN_FIELDS,
    },
    operands: REG2_RDN_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: ORRS_PROPERTIES,
};
// ===========================================================================
// Phase S-2 Step 62 — RP2350 Thumb-16 add/sub imm + CMP imm8 + TST (6 specs)
// ===========================================================================

// =============================== ADDS Rd, Rn, #imm3 ===============================
//
// Encoding `0001_110i_iiNN_NDDD` (0x1C00). Rd ← Rn + zero_extend(imm3).
// Sets N, Z, C, V from `add_with_carry_u32(Rn, imm3, false)`.

const REG2_IMM3_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
    OperandField {
        name: "imm3",
        bits: &[BitRange { lsb: 6, width: 3 }],
    },
];

const REG2_IMM3_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm3",
        kind: OperandKind::Immediate { min: 0, max: 7 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_imm3(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[3] as u32;
}

const ADDS_IMM3_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + imm3",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                pre.reg.r[ops[1] as usize].wrapping_add(ops[2] as u32) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[1] as usize], ops[2] as u32, false);
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[1] as usize], ops[2] as u32, false);
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C == unsigned_overflow",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[1] as usize], ops[2] as u32, false).1
            },
        },
    },
    Property {
        name: "V == signed_overflow",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[1] as usize], ops[2] as u32, false).2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const ADDS_IMM3: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS Rd, Rn, #imm3 (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_1C00,
        width: 2,
        operand_fields: REG2_IMM3_FIELDS,
    },
    operands: REG2_IMM3_OPERANDS,
    setup: setup_imm3,
    execute: execute_thumb16,
    properties: ADDS_IMM3_PROPERTIES,
};

// =============================== SUBS Rd, Rn, #imm3 ===============================
//
// Encoding 0x1E00. Rd ← Rn - imm3 via `add_with_carry_u32(Rn, !imm3, true)`.

const SUBS_IMM3_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - imm3",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                pre.reg.r[ops[1] as usize].wrapping_sub(ops[2] as u32) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[1] as usize], !(ops[2] as u32), true);
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[1] as usize], !(ops[2] as u32), true);
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C (no-borrow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[1] as usize], !(ops[2] as u32), true).1
            },
        },
    },
    Property {
        name: "V (signed overflow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[1] as usize], !(ops[2] as u32), true).2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const SUBS_IMM3: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS Rd, Rn, #imm3 (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_1E00,
        width: 2,
        operand_fields: REG2_IMM3_FIELDS,
    },
    operands: REG2_IMM3_OPERANDS,
    setup: setup_imm3,
    execute: execute_thumb16,
    properties: SUBS_IMM3_PROPERTIES,
};

// =============================== ADDS Rdn, #imm8 ===============================
//
// Encoding `0011_0NNN_iiii_iiii` (0x3000). Rdn ← Rdn + imm8.

const RDN_IMM8_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rdn",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const RDN_IMM8_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rdn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rdn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_rdn_imm8(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rdn = ops[0] as usize;
    state.reg.r[rdn] = ops[2] as u32;
}

const ADDS_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rdn == Rdn + imm8",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                pre.reg.r[ops[0] as usize].wrapping_add(ops[1] as u32) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[0] as usize], ops[1] as u32, false);
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[0] as usize], ops[1] as u32, false);
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C == unsigned_overflow",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[0] as usize], ops[1] as u32, false).1
            },
        },
    },
    Property {
        name: "V == signed_overflow",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[0] as usize], ops[1] as u32, false).2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const ADDS_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS Rdn, #imm8 (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_3000,
        width: 2,
        operand_fields: RDN_IMM8_FIELDS,
    },
    operands: RDN_IMM8_OPERANDS,
    setup: setup_rdn_imm8,
    execute: execute_thumb16,
    properties: ADDS_IMM8_PROPERTIES,
};

// =============================== SUBS Rdn, #imm8 ===============================

const SUBS_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rdn == Rdn - imm8",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                pre.reg.r[ops[0] as usize].wrapping_sub(ops[1] as u32) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true);
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true);
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C (no-borrow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true).1
            },
        },
    },
    Property {
        name: "V (signed overflow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true).2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const SUBS_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS Rdn, #imm8 (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_3800,
        width: 2,
        operand_fields: RDN_IMM8_FIELDS,
    },
    operands: RDN_IMM8_OPERANDS,
    setup: setup_rdn_imm8,
    execute: execute_thumb16,
    properties: SUBS_IMM8_PROPERTIES,
};

// =============================== CMP Rn, #imm8 ===============================
//
// Encoding `0010_1NNN_iiii_iiii` (0x2800). Flags from Rn − imm8; no register write.

const RN_IMM8_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const RN_IMM8_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_rn_imm8(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[2] as u32;
}

const CMP_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "N == bit31(Rn - imm8)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true);
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (Rn - imm8 == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) =
                    add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true);
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C (no-borrow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true).1
            },
        },
    },
    Property {
        name: "V (signed overflow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(pre.reg.r[ops[0] as usize], !(ops[1] as u32), true).2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const CMP_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP Rn, #imm8 (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_2800,
        width: 2,
        operand_fields: RN_IMM8_FIELDS,
    },
    operands: RN_IMM8_OPERANDS,
    setup: setup_rn_imm8,
    execute: execute_thumb16,
    properties: CMP_IMM8_PROPERTIES,
};

// =============================== TST Rn, Rm ===============================
//
// Encoding 0x4200. Flags from Rn AND Rm; no register write. C, V unchanged.

const TST_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "N == bit31(Rn & Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] & pre.reg.r[ops[1] as usize]).0
            },
        },
    },
    Property {
        name: "Z == (Rn & Rm == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] & pre.reg.r[ops[1] as usize]).1
            },
        },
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
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

// TST uses Rn/Rm naming (source-only) but bit layout matches REG2_RDN.
// Reuse REG2_RDN_FIELDS — operand-name "Rdn" vs "Rn" is just a label;
// the encoding bit positions are identical.
pub const TST: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST Rn, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_4200,
        width: 2,
        operand_fields: REG2_RDN_FIELDS,
    },
    operands: REG2_RDN_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: TST_PROPERTIES,
};

// ===========================================================================
// Phase S-2 Step 63 — RP2350 ADCS / SBCS / BICS / MVNS / MULS (5 specs)
// ===========================================================================

// =============================== ADCS Rdn, Rm ===============================
//
// Encoding 0x4140. Rdn ← Rdn + Rm + C. All 4 flags from
// `add_with_carry_u32(Rdn, Rm, pre.C)`.

const ADCS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rdn == Rdn + Rm + pre.C",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                );
                r as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                );
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                );
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C == carry-out",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                )
                .1
            },
        },
    },
    Property {
        name: "V == signed_overflow",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                )
                .2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const ADCS: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADCS Rdn, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_4140,
        width: 2,
        operand_fields: REG2_RDN_FIELDS,
    },
    operands: REG2_RDN_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: ADCS_PROPERTIES,
};

// =============================== SBCS Rdn, Rm ===============================
//
// Encoding 0x4180. Rdn ← Rdn - Rm - !C via
// `add_with_carry_u32(Rdn, !Rm, pre.C)`.

const SBCS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rdn == Rdn - Rm - !pre.C",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                );
                r as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                );
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                );
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C (no-borrow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                )
                .1
            },
        },
    },
    Property {
        name: "V (signed overflow)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
                    pre.reg.apsr.c,
                )
                .2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const SBCS: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBCS Rdn, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_4180,
        width: 2,
        operand_fields: REG2_RDN_FIELDS,
    },
    operands: REG2_RDN_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: SBCS_PROPERTIES,
};

// =============================== BICS Rdn, Rm ===============================
//
// Encoding 0x4380. Rdn ← Rdn AND NOT(Rm). N/Z from result; C/V unchanged.

const BICS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rdn == Rdn & !Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                (pre.reg.r[ops[0] as usize] & !pre.reg.r[ops[1] as usize]) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] & !pre.reg.r[ops[1] as usize]).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize] & !pre.reg.r[ops[1] as usize]).1
            },
        },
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
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const BICS: InstructionSpec<CpuState> = InstructionSpec {
    name: "BICS Rdn, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_4380,
        width: 2,
        operand_fields: REG2_RDN_FIELDS,
    },
    operands: REG2_RDN_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: BICS_PROPERTIES,
};

// =============================== MVNS Rd, Rm ===============================
//
// Encoding 0x43C0. Rd ← NOT(Rm). Dest-only Rd (not seeded by setup —
// execute overwrites it). Operand layout differs from the standard
// REG2_RDN: only one env operand (init_Rm), no init_Rd.

const MVNS_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
];

const MVNS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_mvns(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rm = ops[1] as usize;
    state.reg.r[rm] = ops[2] as u32;
}

const MVNS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == !Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| (!pre.reg.r[ops[1] as usize]) as u64,
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| nz_u32(!pre.reg.r[ops[1] as usize]).0,
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| nz_u32(!pre.reg.r[ops[1] as usize]).1,
        },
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
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const MVNS: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVNS Rd, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_43C0,
        width: 2,
        operand_fields: MVNS_FIELDS,
    },
    operands: MVNS_OPERANDS,
    setup: setup_mvns,
    execute: execute_thumb16,
    properties: MVNS_PROPERTIES,
};

// =============================== MULS Rdm, Rn ===============================
//
// Encoding 0x4340. Rdm ← (Rdm * Rn) low 32 bits. N/Z updated; C/V
// unchanged in ARMv6-M (the ARMv7-M architecture leaves C/V
// unpredictable but ARMv6-M says unchanged).
//
// Bit layout matches REG2_RDN (Rdm at bits[2:0], Rn at bits[5:3]),
// so `setup_reg2` (which seeds both registers from operand env vals)
// works directly: Rdm = init_Rdn (treated as init_Rdm), Rn = init_Rm
// (treated as init_Rn).

const MULS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rdm == Rdm * Rn (low 32 bits)",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                pre.reg.r[ops[0] as usize].wrapping_mul(pre.reg.r[ops[1] as usize]) as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize].wrapping_mul(pre.reg.r[ops[1] as usize])).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                nz_u32(pre.reg.r[ops[0] as usize].wrapping_mul(pre.reg.r[ops[1] as usize])).1
            },
        },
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
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const MULS: InstructionSpec<CpuState> = InstructionSpec {
    name: "MULS Rdm, Rn (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_4340,
        width: 2,
        operand_fields: REG2_RDN_FIELDS,
    },
    operands: REG2_RDN_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: MULS_PROPERTIES,
};
