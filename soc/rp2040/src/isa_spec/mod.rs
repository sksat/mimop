//! RP2040 Thumb-16 instruction spec module.
//!
//! Split into submodules by instruction category:
//!
//! - [`arith_reg`]      — register-form arithmetic (ADDS_REG3, SUBS_REG3, ADCS, SBCS, RSBS, MULS)
//! - [`logic_reg`]      — register-form bitwise logic (ANDS, EORS, ORRS, MVNS, BICS)
//! - [`compare_reg`]    — register-form compare/test (CMP, TST, CMN)
//! - [`shift_reg`]      — register-form shifts (LSLS, LSRS, ASRS, RORS)
//! - [`shift_add_imm`]   — immediate-form shifts + 3-bit immediate add/sub
//! - [`imm8`]             — 8-bit immediate MOV/CMP/ADD/SUB
//! - [`load_store_imm`]   — immediate-offset load/store (LDR/STR/LDRB/STRB/LDRH/STRH imm5, LDR literal, LDR/STR SP-relative)
//! - [`load_store_reg`]   — register-offset load/store (LDR/STR/LDRB/STRB/LDRH/STRH/LDRSB/LDRSH reg)
//! - [`extend_reverse`]   — sign/zero extend + byte reverse (SXTB/SXTH/UXTB/UXTH/REV/REV16/REVSH)
//!
//! Shared helpers ([`setup_reg3`], [`setup_reg2`], [`execute_thumb16`]) live
//! here in the parent module and are accessible to submodules via
//! `use super::*`.

pub(super) use essiun_core::bus::{BusAccessor, MockBus};
pub(super) use essiun_core::isa_spec::{
    BitRange, BusProperty, Encoding, InstructionSpec, OperandDef, OperandField, OperandKind,
    PropFailure, Property, PropertyCheck,
    bv::{add_with_carry_u32, asr_c_u32, lsl_c_u32, lsr_c_u32, nz_u32, ror_c_u32},
};

pub(super) use crate::cpu::execute::execute_one;
pub(super) use crate::cpu::state::CpuState;

/// APSR flag IDs for [`essiun_core::isa_spec::CpuSnapshot::flag`].
pub const FLAG_N: u8 = 0;
pub const FLAG_Z: u8 = 1;
pub const FLAG_C: u8 = 2;
pub const FLAG_V: u8 = 3;

mod arith_reg;
mod barriers;
mod branch;
mod compare_reg;
mod extend_reverse;
mod high_reg;
mod imm8;
mod load_store_imm;
mod load_store_reg;
mod logic_reg;
mod multi_reg;
mod shift_add_imm;
mod shift_reg;
mod sp_relative;
mod system_hint;

pub use arith_reg::*;
pub use barriers::*;
pub use branch::*;
pub use compare_reg::*;
pub use extend_reverse::*;
pub use high_reg::*;
pub use imm8::*;
pub use load_store_imm::*;
pub use load_store_reg::*;
pub use logic_reg::*;
pub use multi_reg::*;
pub use shift_add_imm::*;
pub use shift_reg::*;
pub use sp_relative::*;
pub use system_hint::*;

// ---------------------------------------------------------------------------
// Shared setup / execute helpers for Thumb-16 register-form instructions
// ---------------------------------------------------------------------------
//
// ADDS reg3 / SUBS reg3 share a 3-operand (Rd, Rn, Rm) layout with two
// environment operands (init_Rn, init_Rm). ANDS / EORS / ORRS / ... use
// a 2-operand (Rdn, Rm) layout with two environment operands
// (init_Rdn, init_Rm). The helpers below factor out the setup logic so
// each per-spec wrapper shrinks to a one-line delegate.
//
// Execute, on the other hand, has no spec-specific parameter — all
// Thumb-16 specs just call `execute_one(state, bus, &())`. A single
// shared [`execute_thumb16`] fn pointer is reused by every spec.
//
// # Runner contract (enforced by the S-1 runner, not by these specs)
//
// Before calling these setup helpers, the runner has already:
// 1. Set `state.reg.pc` to the RAM base address of the MockBus
//    (conventionally `0x2000_0000` for RP2040 fixtures).
// 2. Set `state.reg.sp_main` to a valid stack pointer
//    (conventionally `0x2004_0000`).
// 3. Built the 16-bit encoded instruction word from `encoding` +
//    the leading `operand_fields.len()` operands and `bus.load`-ed it
//    at `state.reg.pc`.
//
// `setup_*` only initializes the environment operands (the trailing
// slice of `operands` beyond the encoded register indices) into the
// register file. No bus access, no pc/sp touch.

/// Shared 3-register setup for ADDS reg3 / SUBS reg3 / ... .
///
/// `operands` layout:
/// - `[0]` Rd (encoded, 3 bits) — NOT written by setup (the opcode
///   writes it; setup only seeds inputs)
/// - `[1]` Rn (encoded, 3 bits)
/// - `[2]` Rm (encoded, 3 bits)
/// - `[3]` initial Rn value (env, u32)
/// - `[4]` initial Rm value (env, u32)
///
/// Aliasing (`rn == rm`): the second write wins, so both registers end
/// up at `init_rm`. Properties see `expected = op(init_rm, init_rm)`
/// which the impl also computes — well-defined under any alias pattern.
///
/// Matches the [`SetupFn<S>`] signature directly so specs can use
/// `setup: setup_reg3` without a per-spec wrapper. The `bus` arg is
/// unused (this helper only seeds register state).
pub fn setup_reg3(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    state.reg.r[rn] = ops[3] as u32;
    state.reg.r[rm] = ops[4] as u32;
}

/// Shared 2-register setup for ANDS / EORS / ORRS / ... .
///
/// `operands` layout:
/// - `[0]` Rdn (encoded, 3 bits) — both source and destination
/// - `[1]` Rm  (encoded, 3 bits)
/// - `[2]` initial Rdn value (env, u32)
/// - `[3]` initial Rm  value (env, u32)
///
/// Matches the [`SetupFn<S>`] signature directly so specs can use
/// `setup: setup_reg2` without a per-spec wrapper.
pub fn setup_reg2(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    state.reg.r[rdn] = ops[2] as u32;
    state.reg.r[rm] = ops[3] as u32;
}

/// Shared 2-register setup for *destination-only* specs (MVNS, RSBS):
/// the destination register at `ops[0]` is overwritten by execute, so
/// no init is needed; only the source register at `ops[1]` is seeded
/// from `ops[2]`.
///
/// `operands` layout:
/// - `[0]` Rd  (encoded, 3 bits) — destination only, NOT seeded
/// - `[1]` Rsrc (encoded, 3 bits) — Rm for MVNS, Rn for RSBS
/// - `[2]` initial Rsrc value (env, u32)
pub fn setup_dest_only_src(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let src = ops[1] as usize;
    state.reg.r[src] = ops[2] as u32;
}

/// Shared execute for every Thumb-16 spec: just call the real
/// [`crate::cpu::execute::execute_one`] with unit context. MockBus's
/// blanket `impl<Ctx> BusAccessor<Ctx> for MockBus` absorbs the context
/// type parameter.
///
/// **Hot path is unchanged**: this is a thin wrapper over the existing
/// function. All Thumb-16 specs share the same fn pointer, saving
/// per-spec duplication.
pub(super) fn execute_thumb16(state: &mut CpuState, bus: &mut MockBus) {
    execute_one(state, bus, &()).expect("execute_one should succeed on well-formed Thumb-16");
}

// ---------------------------------------------------------------------------
// Shared encoding fields / operand defs for register-form specs
// ---------------------------------------------------------------------------
//
// The 2-register Thumb-16 data-processing format places Rdn (or Rn) at
// bits[0:2] and Rm at bits[3:5]. ANDS/EORS/ORRS/BICS/ADCS/SBCS/MULS
// label the low register `Rdn` (source-and-destination); CMP/TST/CMN
// label it `Rn` (pure source). The bit layout is identical, only the
// human-readable name differs. Two pairs of consts preserve the
// existing names without changing observable diagnostics.
//
// The 3-register format (ADDS reg3 / SUBS reg3) places Rd at [0:2],
// Rn at [3:5], Rm at [6:8] — a single shared layout suffices.

pub(super) const REG2_RDN_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rdn",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
];

pub(super) const REG2_RDN_OPERANDS: &[OperandDef] = &[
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

pub(super) const REG2_RN_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
];

pub(super) const REG2_RN_OPERANDS: &[OperandDef] = &[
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

// === Destination-only 2-register layouts (MVNS, RSBS) ===
//
// Rd at [0:2] is overwritten by execute (no init operand). The source
// register at [3:5] takes a single env operand. MVNS calls the source
// `Rm` (logical); RSBS calls it `Rn` (arithmetic). Two const variants
// preserve the operand naming for diagnostics.

pub(super) const REG2_DEST_ONLY_RM_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
];

pub(super) const REG2_DEST_ONLY_RM_OPERANDS: &[OperandDef] = &[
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

pub(super) const REG2_DEST_ONLY_RN_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
];

pub(super) const REG2_DEST_ONLY_RN_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

pub(super) const REG3_FIELDS: &[OperandField] = &[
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

pub(super) const REG3_OPERANDS: &[OperandDef] = &[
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

// ---------------------------------------------------------------------------
// Family macros — eliminate boilerplate in spec const definitions
// ---------------------------------------------------------------------------
//
// Mirror the precedent set by `ext_spec!` (extend_reverse.rs) and
// `shift_spec!` (shift_reg.rs). Each macro folds the standard
// `InstructionSpec { ... }` boilerplate into a single line.

/// Build a Thumb-16 2-register spec that uses [`setup_reg2`] +
/// [`execute_thumb16`]. The encoding fields and operand list are passed
/// in via const ident so callers can pick `REG2_RDN_*` (ANDS/EORS/...
/// MULS) or `REG2_RN_*` (CMP/TST/CMN) to preserve operand naming.
macro_rules! reg2_spec {
    ($name:ident, $display:expr, $base:expr, $fields:ident, $operands:ident, $properties:ident) => {
        pub const $name: InstructionSpec<CpuState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base,
                width: 2,
                operand_fields: $fields,
            },
            operands: $operands,
            setup: setup_reg2,
            execute: execute_thumb16,
            properties: $properties,
        };
    };
}
pub(super) use reg2_spec;

/// Build a Thumb-16 destination-only 2-register spec (MVNS, RSBS)
/// that uses [`setup_dest_only_src`] + [`execute_thumb16`]. Rd is
/// destination-only (no init); only the source register at `ops[1]`
/// is seeded from `ops[2]`. Pass `REG2_DEST_ONLY_RM_*` for MVNS
/// (logical, source named Rm) or `REG2_DEST_ONLY_RN_*` for RSBS
/// (arithmetic, source named Rn).
macro_rules! reg2_dest_only_spec {
    ($name:ident, $display:expr, $base:expr, $fields:ident, $operands:ident, $properties:ident) => {
        pub const $name: InstructionSpec<CpuState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base,
                width: 2,
                operand_fields: $fields,
            },
            operands: $operands,
            setup: setup_dest_only_src,
            execute: execute_thumb16,
            properties: $properties,
        };
    };
}
pub(super) use reg2_dest_only_spec;

/// Build a Thumb-16 3-register spec that uses [`setup_reg3`] +
/// [`execute_thumb16`] (ADDS reg3 / SUBS reg3).
macro_rules! reg3_spec {
    ($name:ident, $display:expr, $base:expr, $properties:ident) => {
        pub const $name: InstructionSpec<CpuState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base,
                width: 2,
                operand_fields: REG3_FIELDS,
            },
            operands: REG3_OPERANDS,
            setup: setup_reg3,
            execute: execute_thumb16,
            properties: $properties,
        };
    };
}
pub(super) use reg3_spec;

// ---------------------------------------------------------------------------
// Shared property check functions — thin boilerplate only.
// ---------------------------------------------------------------------------
//
// These check "structural" invariants common across many Thumb-16 specs:
// PC advancement, flag preservation, etc. They do NOT encode any
// instruction-specific semantics (result values, flag computations).
//
// Each spec's Property list still owns its `name:` field, so the runner
// reports spec-specific names on failure. Only the `check:` fn pointer
// is shared.
