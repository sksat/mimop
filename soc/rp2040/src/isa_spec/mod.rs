//! RP2040 Thumb-16 instruction spec module.
//!
//! Split into submodules by instruction category:
//!
//! - [`data_processing`] — register-form data processing (ADDS_REG3..MULS)
//! - [`shift_add_imm`]   — immediate-form shifts + 3-bit immediate add/sub
//! - [`imm8`]             — 8-bit immediate MOV/CMP/ADD/SUB
//! - [`load_store`]       — memory load/store (LDR/STR/LDRB/STRB/LDRH/STRH)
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

mod data_processing;
mod imm8;
mod load_store;
mod shift_add_imm;

pub use data_processing::*;
pub use imm8::*;
pub use load_store::*;
pub use shift_add_imm::*;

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
pub(super) fn setup_reg3(state: &mut CpuState, ops: &[u64]) {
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
pub(super) fn setup_reg2(state: &mut CpuState, ops: &[u64]) {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    state.reg.r[rdn] = ops[2] as u32;
    state.reg.r[rm] = ops[3] as u32;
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

/// PC must advance by exactly 2 (one Thumb-16 halfword).
pub(super) fn prop_pc_advance_by_2(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("PC did not advance by 2"))
    }
}

/// All four APSR flags (N, Z, C, V) must be unchanged.
pub(super) fn prop_nzcv_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.n == pre.reg.apsr.n
        && post.reg.apsr.z == pre.reg.apsr.z
        && post.reg.apsr.c == pre.reg.apsr.c
        && post.reg.apsr.v == pre.reg.apsr.v
    {
        Ok(())
    } else {
        Err(PropFailure::new("NZCV flags changed (should be unchanged)"))
    }
}

/// C flag must be unchanged.
pub(super) fn prop_c_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new("C flag changed (should be unchanged)"))
    }
}

/// V flag must be unchanged.
pub(super) fn prop_v_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.v == pre.reg.apsr.v {
        Ok(())
    } else {
        Err(PropFailure::new("V flag changed (should be unchanged)"))
    }
}
