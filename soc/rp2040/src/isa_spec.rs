//! Phase S-0 hand-coded sample: RP2040 Thumb-16 `ADDS Rd, Rn, Rm` spec.
//!
//! This file is a Phase S-0 deliverable (DESIGN.md §13.7 / §17 B).
//! Its job is to prove that a single [`essiun_core::isa_spec::InstructionSpec<S>`]
//! can express a real Cortex-M0+ instruction without introducing any
//! performance cost on the hot path.
//!
//! The spec data is `pub const`, so all arrays and function pointers live
//! in rodata. No runtime `Vec` construction. The execute adapter
//! ([`execute_adds_reg3`]) calls into the existing
//! [`crate::cpu::execute::execute_one`] unchanged.
//!
//! # Phase S-0 status
//!
//! - [`ADDS_REG3`] compiles as a `const` and is referenced from
//!   `essiun_testkit::properties::run` (stub) for type-checking only.
//! - The proptest runner that consumes this spec is a Phase S-1
//!   deliverable. Until S-1, `cargo check` is the only validation; there
//!   are no `#[test]` functions in this file.

use essiun_core::bus::{BusAccessor, MockBus};
use essiun_core::isa_spec::{
    BitRange, BusProperty, Encoding, InstructionSpec, OperandDef, OperandField, OperandKind,
    PropFailure, Property,
    bv::{add_with_carry_u32, asr_c_u32, lsl_c_u32, lsr_c_u32, nz_u32, ror_c_u32},
};

use crate::cpu::execute::execute_one;
use crate::cpu::state::CpuState;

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
fn setup_reg3(state: &mut CpuState, ops: &[u64]) {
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
fn setup_reg2(state: &mut CpuState, ops: &[u64]) {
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
fn execute_thumb16(state: &mut CpuState, bus: &mut MockBus) {
    execute_one(state, bus, &()).expect("execute_one should succeed on well-formed Thumb-16");
}

// ---------------------------------------------------------------------------
// Per-spec setup wrappers
// ---------------------------------------------------------------------------

/// Setup wrapper for `ADDS Rd, Rn, Rm`. See [`setup_reg3`].
fn setup_adds_reg3(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg3(state, ops);
}

// ---------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------

fn prop_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let expected = pre.reg.r[rn].wrapping_add(pre.reg.r[rm]);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS result mismatch"))
    }
}

fn prop_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], pre.reg.r[rm], false);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS N flag mismatch"))
    }
}

fn prop_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], pre.reg.r[rm], false);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS Z flag mismatch"))
    }
}

fn prop_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rn], pre.reg.r[rm], false);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS C flag mismatch"))
    }
}

fn prop_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rn], pre.reg.r[rm], false);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS V flag mismatch"))
    }
}

fn prop_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS PC did not advance by 2"))
    }
}

// ---------------------------------------------------------------------------
// The spec
// ---------------------------------------------------------------------------

const ADDS_REG3_ENCODING: Encoding = Encoding {
    // ADDS Rd, Rn, Rm (Thumb-16 T1): 0001100_Rm_Rn_Rd → 0x1800 base
    base: 0x0000_1800,
    width: 2,
    operand_fields: &[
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
    ],
};

const ADDS_REG3_OPERANDS: &[OperandDef] = &[
    // Encoded operands (in the 16-bit instruction word)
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
    // Environment operands (initial register values)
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

const ADDS_REG3_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rn + Rm",
        check: prop_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_flag_z,
    },
    Property {
        name: "C == unsigned_overflow(Rn + Rm)",
        check: prop_flag_c,
    },
    Property {
        name: "V == signed_overflow(Rn + Rm)",
        check: prop_flag_v,
    },
    Property {
        name: "PC advances by 2",
        check: prop_pc_advance,
    },
];

/// RP2040 Thumb-16 `ADDS Rd, Rn, Rm` (3-register form) specification.
pub const ADDS_REG3: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS (Thumb-16, 3-register)",
    encoding: ADDS_REG3_ENCODING,
    operands: ADDS_REG3_OPERANDS,
    setup: setup_adds_reg3,
    execute: execute_thumb16,
    properties: ADDS_REG3_PROPERTIES,
};

// ---------------------------------------------------------------------------
// SUBS Rd, Rn, Rm (Thumb-16, T1) — Phase S-2 Step 3
// ---------------------------------------------------------------------------
//
// Encoding: `0001 101m mmNN Nddd` → 0x1A00 base. Same shape as ADDS reg3
// with the operation bit flipped. The reference formula for SUBS is
// `AddWithCarry(Rn, NOT(Rm), '1')` (ARM ARM A8.8.222), so the property
// side calls `add_with_carry_u32(rn, !rm, true)` and reuses the same
// carry/overflow extraction as ADDS.
//
// Key contrast vs ADDS: ARM's C flag on SUBS is the *carry-out* of the
// AddWithCarry formulation, which equals "no borrow" (C=1 when the
// subtraction did NOT underflow). This is the opposite semantic of
// AVR's SUB C flag — see `core/src/isa_spec/bv.rs::sub_with_borrow_u8`.

/// Setup wrapper for `SUBS Rd, Rn, Rm`. See [`setup_reg3`] for the
/// shared 3-register layout and aliasing handling.
fn setup_subs_reg3(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg3(state, ops);
}

fn prop_subs_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let expected = pre.reg.r[rn].wrapping_sub(pre.reg.r[rm]);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS result mismatch"))
    }
}

fn prop_subs_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    // SUBS = AddWithCarry(Rn, NOT(Rm), 1).
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS N flag mismatch"))
    }
}

fn prop_subs_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS Z flag mismatch"))
    }
}

fn prop_subs_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    // ARM SUBS C = "no borrow" = carry-out of AddWithCarry(Rn, !Rm, 1).
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUBS C flag mismatch (C=1 means no borrow)",
        ))
    }
}

fn prop_subs_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS V flag mismatch"))
    }
}

fn prop_subs_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS PC did not advance by 2"))
    }
}

const SUBS_REG3_ENCODING: Encoding = Encoding {
    // SUBS Rd, Rn, Rm (Thumb-16 T1): 0001 101m mmNN Nddd → 0x1A00 base.
    base: 0x0000_1A00,
    width: 2,
    operand_fields: &[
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
    ],
};

const SUBS_REG3_OPERANDS: &[OperandDef] = &[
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

const SUBS_REG3_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rn - Rm",
        check: prop_subs_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_subs_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_subs_flag_z,
    },
    Property {
        name: "C == !borrow(Rn - Rm) (ARM convention)",
        check: prop_subs_flag_c,
    },
    Property {
        name: "V == signed_overflow(Rn - Rm)",
        check: prop_subs_flag_v,
    },
    Property {
        name: "PC advances by 2",
        check: prop_subs_pc_advance,
    },
];

/// RP2040 Thumb-16 `SUBS Rd, Rn, Rm` (3-register form) specification.
pub const SUBS_REG3: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS (Thumb-16, 3-register)",
    encoding: SUBS_REG3_ENCODING,
    operands: SUBS_REG3_OPERANDS,
    setup: setup_subs_reg3,
    execute: execute_thumb16,
    properties: SUBS_REG3_PROPERTIES,
};

// ---------------------------------------------------------------------------
// ANDS Rd, Rm (Thumb-16, T1) — Phase S-2 Step 3
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0000 00mm mRdn` → 0x4000 base. Two-register form: Rdn
// is both source and destination, Rm is the second source. Operation is
// `Rdn = Rdn & Rm` (bit-wise AND). Flags: N and Z updated from the
// result; **C and V are unchanged** (preserved from pre-state). This
// is the first spec in the Phase S framework with "flag unchanged"
// properties, exercising a predicate shape that ADDS/SUBS/UXTB did not.
//
// Operand layout:
// - `[0]` Rdn (encoded, 3 bits)
// - `[1]` Rm  (encoded, 3 bits)
// - `[2]` init_Rdn (env, u32)
// - `[3]` init_Rm  (env, u32)

/// Setup wrapper for `ANDS Rdn, Rm`. See [`setup_reg2`].
fn setup_ands(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

fn prop_ands_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let expected = pre.reg.r[rdn] & pre.reg.r[rm];
    if post.reg.r[rdn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ANDS result mismatch"))
    }
}

fn prop_ands_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (n, _) = nz_u32(pre.reg.r[rdn] & pre.reg.r[rm]);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("ANDS N flag mismatch"))
    }
}

fn prop_ands_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, z) = nz_u32(pre.reg.r[rdn] & pre.reg.r[rm]);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("ANDS Z flag mismatch"))
    }
}

fn prop_ands_flag_c_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ANDS C flag changed (should be unchanged)",
        ))
    }
}

fn prop_ands_flag_v_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.v == pre.reg.apsr.v {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ANDS V flag changed (should be unchanged)",
        ))
    }
}

fn prop_ands_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("ANDS PC did not advance by 2"))
    }
}

const ANDS_ENCODING: Encoding = Encoding {
    // ANDS Rdn, Rm (Thumb-16 T1): 0100 0000 00mm mRdn → 0x4000 base.
    base: 0x0000_4000,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rdn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const ANDS_OPERANDS: &[OperandDef] = &[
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

const ANDS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn & Rm",
        check: prop_ands_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_ands_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_ands_flag_z,
    },
    Property {
        name: "C unchanged",
        check: prop_ands_flag_c_unchanged,
    },
    Property {
        name: "V unchanged",
        check: prop_ands_flag_v_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_ands_pc_advance,
    },
];

/// RP2040 Thumb-16 `ANDS Rdn, Rm` (2-register, data-processing) specification.
pub const ANDS: InstructionSpec<CpuState> = InstructionSpec {
    name: "ANDS (Thumb-16, 2-register)",
    encoding: ANDS_ENCODING,
    operands: ANDS_OPERANDS,
    setup: setup_ands,
    execute: execute_thumb16,
    properties: ANDS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// EORS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 5
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0001 Rm Rdn` → 0x4040 base (data-processing register
// op=0b0001). Identical layout to ANDS with a different op field, so
// re-uses [`setup_reg2`] and [`execute_thumb16`]. Same flag semantics
// as ANDS: N/Z updated from result, C and V unchanged.

fn setup_eors(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

fn prop_eors_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let expected = pre.reg.r[rdn] ^ pre.reg.r[rm];
    if post.reg.r[rdn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EORS result mismatch"))
    }
}

fn prop_eors_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (n, _) = nz_u32(pre.reg.r[rdn] ^ pre.reg.r[rm]);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("EORS N flag mismatch"))
    }
}

fn prop_eors_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, z) = nz_u32(pre.reg.r[rdn] ^ pre.reg.r[rm]);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("EORS Z flag mismatch"))
    }
}

fn prop_eors_flag_c_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "EORS C flag changed (should be unchanged)",
        ))
    }
}

fn prop_eors_flag_v_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.v == pre.reg.apsr.v {
        Ok(())
    } else {
        Err(PropFailure::new(
            "EORS V flag changed (should be unchanged)",
        ))
    }
}

fn prop_eors_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("EORS PC did not advance by 2"))
    }
}

const EORS_ENCODING: Encoding = Encoding {
    // EORS Rdn, Rm (Thumb-16 T1): 0100 0001 00mm mRdn → 0x4040 base
    base: 0x0000_4040,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rdn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const EORS_OPERANDS: &[OperandDef] = &[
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

const EORS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn ^ Rm",
        check: prop_eors_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_eors_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_eors_flag_z,
    },
    Property {
        name: "C unchanged",
        check: prop_eors_flag_c_unchanged,
    },
    Property {
        name: "V unchanged",
        check: prop_eors_flag_v_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_eors_pc_advance,
    },
];

/// RP2040 Thumb-16 `EORS Rdn, Rm` specification.
pub const EORS: InstructionSpec<CpuState> = InstructionSpec {
    name: "EORS (Thumb-16, 2-register)",
    encoding: EORS_ENCODING,
    operands: EORS_OPERANDS,
    setup: setup_eors,
    execute: execute_thumb16,
    properties: EORS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// ORRS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 5
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0011 00 Rm Rdn` → 0x4300 base (data-processing
// register op=0b1100). Same 2-register layout and N/Z-only flag
// semantics as ANDS/EORS.

fn setup_orrs(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

fn prop_orrs_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let expected = pre.reg.r[rdn] | pre.reg.r[rm];
    if post.reg.r[rdn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORRS result mismatch"))
    }
}

fn prop_orrs_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (n, _) = nz_u32(pre.reg.r[rdn] | pre.reg.r[rm]);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("ORRS N flag mismatch"))
    }
}

fn prop_orrs_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, z) = nz_u32(pre.reg.r[rdn] | pre.reg.r[rm]);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("ORRS Z flag mismatch"))
    }
}

fn prop_orrs_flag_c_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORRS C flag changed (should be unchanged)",
        ))
    }
}

fn prop_orrs_flag_v_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.v == pre.reg.apsr.v {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORRS V flag changed (should be unchanged)",
        ))
    }
}

fn prop_orrs_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("ORRS PC did not advance by 2"))
    }
}

const ORRS_ENCODING: Encoding = Encoding {
    // ORRS Rdn, Rm (Thumb-16 T1): 0100 0011 00mm mRdn → 0x4300 base
    base: 0x0000_4300,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rdn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const ORRS_OPERANDS: &[OperandDef] = &[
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

const ORRS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn | Rm",
        check: prop_orrs_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_orrs_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_orrs_flag_z,
    },
    Property {
        name: "C unchanged",
        check: prop_orrs_flag_c_unchanged,
    },
    Property {
        name: "V unchanged",
        check: prop_orrs_flag_v_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_orrs_pc_advance,
    },
];

/// RP2040 Thumb-16 `ORRS Rdn, Rm` specification.
pub const ORRS: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORRS (Thumb-16, 2-register)",
    encoding: ORRS_ENCODING,
    operands: ORRS_OPERANDS,
    setup: setup_orrs,
    execute: execute_thumb16,
    properties: ORRS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// MVNS Rd, Rm (Thumb-16, T1) — Phase S-2 Step 6
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0011 11 Rm Rd` → 0x43C0 base (data-processing
// register op=0b1111). Unlike ANDS/EORS/ORRS/BICS, MVNS has a
// destination-only `Rd` (not `Rdn`): Rd is written but never read,
// and Rm is the sole source. The operand layout is therefore
// `[Rd, Rm, init_Rm]` — only one environment operand, not two.
//
// Semantics (ARM ARM A8.8.117): `Rd = NOT(Rm); APSR.NZ updated from
// result; C, V unchanged`. This is the first S-2 spec with an
// asymmetric operand shape (source and destination are distinct
// registers), so it uses its own setup wrapper rather than reusing
// [`setup_reg2`].

fn setup_mvns(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // Rd = ops[0] is destination-only (overwritten by execute); no init needed.
    // Rm = ops[1], init_Rm = ops[2].
    let rm = ops[1] as usize;
    state.reg.r[rm] = ops[2] as u32;
}

fn prop_mvns_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rm = ops[1] as usize;
    let expected = !pre.reg.r[rm];
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MVNS result mismatch"))
    }
}

fn prop_mvns_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[1] as usize;
    let (n, _) = nz_u32(!pre.reg.r[rm]);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("MVNS N flag mismatch"))
    }
}

fn prop_mvns_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[1] as usize;
    let (_, z) = nz_u32(!pre.reg.r[rm]);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("MVNS Z flag mismatch"))
    }
}

fn prop_mvns_flag_c_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MVNS C flag changed (should be unchanged)",
        ))
    }
}

fn prop_mvns_flag_v_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.v == pre.reg.apsr.v {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MVNS V flag changed (should be unchanged)",
        ))
    }
}

fn prop_mvns_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("MVNS PC did not advance by 2"))
    }
}

const MVNS_ENCODING: Encoding = Encoding {
    // MVNS Rd, Rm (Thumb-16 T1): 0100 0011 11mm mRdd → 0x43C0 base
    base: 0x0000_43C0,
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

const MVNS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    // Only one environment operand — Rd doesn't need init (destination-only).
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const MVNS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == NOT(Rm)",
        check: prop_mvns_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_mvns_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_mvns_flag_z,
    },
    Property {
        name: "C unchanged",
        check: prop_mvns_flag_c_unchanged,
    },
    Property {
        name: "V unchanged",
        check: prop_mvns_flag_v_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_mvns_pc_advance,
    },
];

/// RP2040 Thumb-16 `MVNS Rd, Rm` (bitwise NOT) specification.
pub const MVNS: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVNS (Thumb-16, 2-register)",
    encoding: MVNS_ENCODING,
    operands: MVNS_OPERANDS,
    setup: setup_mvns,
    execute: execute_thumb16,
    properties: MVNS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// BICS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 6
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0011 10 Rm Rdn` → 0x4380 base (data-processing
// register op=0b1110). Bit-Clear: `Rdn = Rdn AND NOT(Rm)`. Same
// 2-register layout and N/Z-only flag semantics as ANDS/EORS/ORRS,
// so reuses [`setup_reg2`] + [`execute_thumb16`].

fn setup_bics(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

fn prop_bics_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let expected = pre.reg.r[rdn] & !pre.reg.r[rm];
    if post.reg.r[rdn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BICS result mismatch"))
    }
}

fn prop_bics_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (n, _) = nz_u32(pre.reg.r[rdn] & !pre.reg.r[rm]);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("BICS N flag mismatch"))
    }
}

fn prop_bics_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, z) = nz_u32(pre.reg.r[rdn] & !pre.reg.r[rm]);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("BICS Z flag mismatch"))
    }
}

fn prop_bics_flag_c_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BICS C flag changed (should be unchanged)",
        ))
    }
}

fn prop_bics_flag_v_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.v == pre.reg.apsr.v {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BICS V flag changed (should be unchanged)",
        ))
    }
}

fn prop_bics_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("BICS PC did not advance by 2"))
    }
}

const BICS_ENCODING: Encoding = Encoding {
    // BICS Rdn, Rm (Thumb-16 T1): 0100 0011 10mm mRdn → 0x4380 base
    base: 0x0000_4380,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rdn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const BICS_OPERANDS: &[OperandDef] = &[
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

const BICS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn & NOT(Rm)",
        check: prop_bics_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_bics_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_bics_flag_z,
    },
    Property {
        name: "C unchanged",
        check: prop_bics_flag_c_unchanged,
    },
    Property {
        name: "V unchanged",
        check: prop_bics_flag_v_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_bics_pc_advance,
    },
];

/// RP2040 Thumb-16 `BICS Rdn, Rm` (bit-clear) specification.
pub const BICS: InstructionSpec<CpuState> = InstructionSpec {
    name: "BICS (Thumb-16, 2-register)",
    encoding: BICS_ENCODING,
    operands: BICS_OPERANDS,
    setup: setup_bics,
    execute: execute_thumb16,
    properties: BICS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// CMP Rn, Rm (Thumb-16, T1) — Phase S-2 Step 6
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0010 10 Rm Rn` → 0x4280 base (data-processing
// register op=0b1010). **Flag-only instruction**: subtract Rn - Rm and
// set N/Z/C/V but discard the result. Unlike SUBS, *no register is
// written*. Both Rn and Rm are pure sources; the spec has explicit
// "Rn unchanged" / "Rm unchanged" properties to catch a regression
// where the impl accidentally writes back to one of them.
//
// Flag semantics match SUBS: `AddWithCarry(Rn, NOT(Rm), 1)` with the
// same "C = no borrow" ARM convention.

fn setup_cmp(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // Reuse setup_reg2 — it writes both "destinations" but CMP treats
    // both as pure sources. Since neither is written by execute, the
    // pre-state register values survive and the properties see the
    // expected inputs.
    setup_reg2(state, ops);
}

fn prop_cmp_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("CMP N flag mismatch"))
    }
}

fn prop_cmp_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("CMP Z flag mismatch"))
    }
}

fn prop_cmp_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new(
            "CMP C flag mismatch (C=1 means no borrow)",
        ))
    }
}

fn prop_cmp_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("CMP V flag mismatch"))
    }
}

fn prop_cmp_rn_unchanged(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new("CMP must not write Rn (flag-only op)"))
    }
}

fn prop_cmp_rm_unchanged(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[1] as usize;
    if post.reg.r[rm] == pre.reg.r[rm] {
        Ok(())
    } else {
        Err(PropFailure::new("CMP must not write Rm (flag-only op)"))
    }
}

fn prop_cmp_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("CMP PC did not advance by 2"))
    }
}

const CMP_ENCODING: Encoding = Encoding {
    // CMP Rn, Rm (Thumb-16 T1): 0100 0010 10mm mRnn → 0x4280 base
    base: 0x0000_4280,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const CMP_OPERANDS: &[OperandDef] = &[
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

const CMP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn - Rm)",
        check: prop_cmp_flag_n,
    },
    Property {
        name: "Z == (Rn - Rm == 0)",
        check: prop_cmp_flag_z,
    },
    Property {
        name: "C == !borrow(Rn - Rm)",
        check: prop_cmp_flag_c,
    },
    Property {
        name: "V == signed_overflow(Rn - Rm)",
        check: prop_cmp_flag_v,
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: prop_cmp_rn_unchanged,
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: prop_cmp_rm_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_cmp_pc_advance,
    },
];

/// RP2040 Thumb-16 `CMP Rn, Rm` (register-form compare) specification.
pub const CMP: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP (Thumb-16, 2-register)",
    encoding: CMP_ENCODING,
    operands: CMP_OPERANDS,
    setup: setup_cmp,
    execute: execute_thumb16,
    properties: CMP_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Register-form shifts: LSLS / LSRS / ASRS / RORS (Phase S-2 Step 8)
// ---------------------------------------------------------------------------
//
// All four register-form shifts share the same 2-register layout as
// ANDS/EORS/ORRS/BICS: `Rdn` (both source and destination) + `Rs`
// (shift amount, read as 8-bit low byte). They introduce a new
// predicate shape: **shifter carry-out**.
//
// Per ARM ARM A5.2.2 (`Shift_C`), when the shift amount is 0 the
// operation is a NOP — `Rdn` is unchanged, `APSR.C` is preserved, and
// only `APSR.N`/`APSR.Z` are updated from the unchanged value. When
// the shift amount is >= 1, `APSR.C` is computed from the input value
// and shift count, and the result is written back to `Rdn`. `APSR.V`
// is never touched.
//
// The reference helpers [`lsl_c_u32`], [`lsr_c_u32`], [`asr_c_u32`],
// [`ror_c_u32`] in [`bv`] return `(result, Option<bool>)` where
// `None` means "C unchanged". The properties resolve `None` via
// `pre.apsr.c` to compute the expected post-state C, unifying the
// "compute" and "preserve" paths in a single equality check.
//
// The four specs are structurally identical except for:
// 1. The `base` encoding word (op bits 9-6 change per shift op).
// 2. Which reference helper is called (`lsl_c_u32` vs `lsr_c_u32`
//    vs ...).
// 3. The human-readable property names ("result == Rdn << Rs" etc.).
//
// A `shift_spec!` macro factors out the boilerplate; each spec then
// fits in ~25 lines of invocation. See the macro definition immediately
// below for details.

/// Generate a complete register-form shift spec: setup wrapper,
/// property functions, encoding/operand/property arrays, and the
/// public `InstructionSpec` const.
///
/// Macro arguments:
/// - `$name`: the `pub const` identifier (e.g. `LSLS`).
/// - `$spec_name`: human-readable instruction name (string literal).
/// - `$base`: encoding base word (u32 literal).
/// - `$reference`: reference shift helper (`lsl_c_u32`, etc.).
/// - `$op_desc`: a short description like `"Rdn << Rs"` for diagnostics.
///
/// The macro is file-local and expands into ~12 items per invocation.
macro_rules! shift_spec {
    (
        $name:ident,
        $name_str:expr,
        $base:expr,
        $reference:ident,
        $op_desc:expr,
        $setup_fn:ident,
        $prop_result:ident,
        $prop_n:ident,
        $prop_z:ident,
        $prop_c:ident,
        $prop_v_unchanged:ident,
        $prop_pc:ident,
        $encoding_const:ident,
        $operands_const:ident,
        $properties_const:ident $(,)?
    ) => {
        fn $setup_fn(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
            setup_reg2(state, ops);
        }

        fn $prop_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
            let rdn = ops[0] as usize;
            let rs = ops[1] as usize;
            let (expected, _) = $reference(pre.reg.r[rdn], pre.reg.r[rs]);
            if post.reg.r[rdn] == expected {
                Ok(())
            } else {
                Err(PropFailure::new(concat!(
                    $name_str,
                    " result mismatch (",
                    $op_desc,
                    ")"
                )))
            }
        }

        fn $prop_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
            let rdn = ops[0] as usize;
            let rs = ops[1] as usize;
            let (result, _) = $reference(pre.reg.r[rdn], pre.reg.r[rs]);
            let (n, _) = nz_u32(result);
            if post.reg.apsr.n == n {
                Ok(())
            } else {
                Err(PropFailure::new(concat!($name_str, " N flag mismatch")))
            }
        }

        fn $prop_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
            let rdn = ops[0] as usize;
            let rs = ops[1] as usize;
            let (result, _) = $reference(pre.reg.r[rdn], pre.reg.r[rs]);
            let (_, z) = nz_u32(result);
            if post.reg.apsr.z == z {
                Ok(())
            } else {
                Err(PropFailure::new(concat!($name_str, " Z flag mismatch")))
            }
        }

        fn $prop_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
            let rdn = ops[0] as usize;
            let rs = ops[1] as usize;
            // `c_opt == None` means "C preserved"; resolve via pre.apsr.c
            // so the property unifies the compute-vs-preserve paths.
            let (_, c_opt) = $reference(pre.reg.r[rdn], pre.reg.r[rs]);
            let expected_c = c_opt.unwrap_or(pre.reg.apsr.c);
            if post.reg.apsr.c == expected_c {
                Ok(())
            } else {
                Err(PropFailure::new(concat!(
                    $name_str,
                    " C flag mismatch (shift carry-out or preservation)"
                )))
            }
        }

        fn $prop_v_unchanged(
            pre: &CpuState,
            post: &CpuState,
            _ops: &[u64],
        ) -> Result<(), PropFailure> {
            if post.reg.apsr.v == pre.reg.apsr.v {
                Ok(())
            } else {
                Err(PropFailure::new(concat!(
                    $name_str,
                    " V flag changed (should be unchanged)"
                )))
            }
        }

        fn $prop_pc(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
            if post.reg.pc == pre.reg.pc.wrapping_add(2) {
                Ok(())
            } else {
                Err(PropFailure::new(concat!(
                    $name_str,
                    " PC did not advance by 2"
                )))
            }
        }

        const $encoding_const: Encoding = Encoding {
            base: $base,
            width: 2,
            operand_fields: &[
                OperandField {
                    name: "Rdn",
                    bits: &[BitRange { lsb: 0, width: 3 }],
                },
                OperandField {
                    name: "Rs",
                    bits: &[BitRange { lsb: 3, width: 3 }],
                },
            ],
        };

        const $operands_const: &[OperandDef] = &[
            OperandDef {
                name: "Rdn",
                kind: OperandKind::Register { max: 7 },
            },
            OperandDef {
                name: "Rs",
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
                name: "init_Rs",
                kind: OperandKind::Immediate {
                    min: 0,
                    max: u32::MAX as u64,
                },
            },
        ];

        const $properties_const: &[Property<CpuState>] = &[
            Property {
                name: concat!("result == ", $op_desc),
                check: $prop_result,
            },
            Property {
                name: "N == bit31(result)",
                check: $prop_n,
            },
            Property {
                name: "Z == (result == 0)",
                check: $prop_z,
            },
            Property {
                name: "C == shift carry-out (or preserved if shift == 0)",
                check: $prop_c,
            },
            Property {
                name: "V unchanged",
                check: $prop_v_unchanged,
            },
            Property {
                name: "PC advances by 2",
                check: $prop_pc,
            },
        ];

        #[doc = concat!("RP2040 Thumb-16 `", $name_str, "` register-form shift specification.")]
        pub const $name: InstructionSpec<CpuState> = InstructionSpec {
            name: $name_str,
            encoding: $encoding_const,
            operands: $operands_const,
            setup: $setup_fn,
            execute: execute_thumb16,
            properties: $properties_const,
        };
    };
}

shift_spec!(
    LSLS,
    "LSLS (Thumb-16, register)",
    0x0000_4080,
    lsl_c_u32,
    "Rdn << (Rs & 0xFF)",
    setup_lsls,
    prop_lsls_result,
    prop_lsls_flag_n,
    prop_lsls_flag_z,
    prop_lsls_flag_c,
    prop_lsls_flag_v_unchanged,
    prop_lsls_pc_advance,
    LSLS_ENCODING,
    LSLS_OPERANDS,
    LSLS_PROPERTIES,
);

shift_spec!(
    LSRS,
    "LSRS (Thumb-16, register)",
    0x0000_40C0,
    lsr_c_u32,
    "Rdn >> (Rs & 0xFF)",
    setup_lsrs,
    prop_lsrs_result,
    prop_lsrs_flag_n,
    prop_lsrs_flag_z,
    prop_lsrs_flag_c,
    prop_lsrs_flag_v_unchanged,
    prop_lsrs_pc_advance,
    LSRS_ENCODING,
    LSRS_OPERANDS,
    LSRS_PROPERTIES,
);

shift_spec!(
    ASRS,
    "ASRS (Thumb-16, register)",
    0x0000_4100,
    asr_c_u32,
    "(Rdn as i32) >> (Rs & 0xFF)",
    setup_asrs,
    prop_asrs_result,
    prop_asrs_flag_n,
    prop_asrs_flag_z,
    prop_asrs_flag_c,
    prop_asrs_flag_v_unchanged,
    prop_asrs_pc_advance,
    ASRS_ENCODING,
    ASRS_OPERANDS,
    ASRS_PROPERTIES,
);

shift_spec!(
    RORS,
    "RORS (Thumb-16, register)",
    0x0000_41C0,
    ror_c_u32,
    "Rdn.rotate_right((Rs & 0xFF) & 31)",
    setup_rors,
    prop_rors_result,
    prop_rors_flag_n,
    prop_rors_flag_z,
    prop_rors_flag_c,
    prop_rors_flag_v_unchanged,
    prop_rors_pc_advance,
    RORS_ENCODING,
    RORS_OPERANDS,
    RORS_PROPERTIES,
);

// ---------------------------------------------------------------------------
// TST Rn, Rm (Thumb-16, T1) — Phase S-2 Step 9
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0010 00 Rm Rn` → 0x4200 base (data-processing
// register op=0b1000). **Flag-only AND** — computes `Rn & Rm` and
// updates N/Z from the result, but discards the result and leaves
// C, V, and both source registers unchanged. Analogous to CMP
// (which is flag-only subtract), but the flag set is narrower:
// only N/Z are touched, not C/V.

fn setup_tst(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

fn prop_tst_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (n, _) = nz_u32(pre.reg.r[rn] & pre.reg.r[rm]);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("TST N flag mismatch"))
    }
}

fn prop_tst_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, z) = nz_u32(pre.reg.r[rn] & pre.reg.r[rm]);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("TST Z flag mismatch"))
    }
}

fn prop_tst_flag_c_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new("TST C flag changed (should be unchanged)"))
    }
}

fn prop_tst_flag_v_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.v == pre.reg.apsr.v {
        Ok(())
    } else {
        Err(PropFailure::new("TST V flag changed (should be unchanged)"))
    }
}

fn prop_tst_rn_unchanged(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new("TST must not write Rn (flag-only op)"))
    }
}

fn prop_tst_rm_unchanged(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[1] as usize;
    if post.reg.r[rm] == pre.reg.r[rm] {
        Ok(())
    } else {
        Err(PropFailure::new("TST must not write Rm (flag-only op)"))
    }
}

fn prop_tst_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("TST PC did not advance by 2"))
    }
}

const TST_ENCODING: Encoding = Encoding {
    base: 0x0000_4200,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const TST_OPERANDS: &[OperandDef] = &[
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

const TST_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn & Rm)",
        check: prop_tst_flag_n,
    },
    Property {
        name: "Z == (Rn & Rm == 0)",
        check: prop_tst_flag_z,
    },
    Property {
        name: "C unchanged",
        check: prop_tst_flag_c_unchanged,
    },
    Property {
        name: "V unchanged",
        check: prop_tst_flag_v_unchanged,
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: prop_tst_rn_unchanged,
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: prop_tst_rm_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_tst_pc_advance,
    },
];

/// RP2040 Thumb-16 `TST Rn, Rm` (flag-only AND) specification.
pub const TST: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST (Thumb-16, 2-register)",
    encoding: TST_ENCODING,
    operands: TST_OPERANDS,
    setup: setup_tst,
    execute: execute_thumb16,
    properties: TST_PROPERTIES,
};

// ---------------------------------------------------------------------------
// CMN Rn, Rm (Thumb-16, T1) — Phase S-2 Step 9
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0010 11 Rm Rn` → 0x42C0 base (op=0b1011).
// **Flag-only add** — computes `AddWithCarry(Rn, Rm, 0)` and updates
// all 4 flags (N/Z/C/V) but discards the result. Complement of CMP
// (flag-only subtract): CMN uses ADD instead of SUB-via-AWC, so C=1
// here means unsigned carry-out (overflow), not "no borrow" as in
// CMP/SUBS.

fn setup_cmn(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

fn prop_cmn_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], pre.reg.r[rm], false);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("CMN N flag mismatch"))
    }
}

fn prop_cmn_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], pre.reg.r[rm], false);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("CMN Z flag mismatch"))
    }
}

fn prop_cmn_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rn], pre.reg.r[rm], false);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new("CMN C flag mismatch (unsigned carry-out)"))
    }
}

fn prop_cmn_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rn], pre.reg.r[rm], false);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("CMN V flag mismatch"))
    }
}

fn prop_cmn_rn_unchanged(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new("CMN must not write Rn (flag-only op)"))
    }
}

fn prop_cmn_rm_unchanged(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[1] as usize;
    if post.reg.r[rm] == pre.reg.r[rm] {
        Ok(())
    } else {
        Err(PropFailure::new("CMN must not write Rm (flag-only op)"))
    }
}

fn prop_cmn_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("CMN PC did not advance by 2"))
    }
}

const CMN_ENCODING: Encoding = Encoding {
    base: 0x0000_42C0,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const CMN_OPERANDS: &[OperandDef] = &[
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

const CMN_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn + Rm)",
        check: prop_cmn_flag_n,
    },
    Property {
        name: "Z == (Rn + Rm == 0)",
        check: prop_cmn_flag_z,
    },
    Property {
        name: "C == unsigned_carry(Rn + Rm)",
        check: prop_cmn_flag_c,
    },
    Property {
        name: "V == signed_overflow(Rn + Rm)",
        check: prop_cmn_flag_v,
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: prop_cmn_rn_unchanged,
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: prop_cmn_rm_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_cmn_pc_advance,
    },
];

/// RP2040 Thumb-16 `CMN Rn, Rm` (flag-only add) specification.
pub const CMN: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN (Thumb-16, 2-register)",
    encoding: CMN_ENCODING,
    operands: CMN_OPERANDS,
    setup: setup_cmn,
    execute: execute_thumb16,
    properties: CMN_PROPERTIES,
};

// ---------------------------------------------------------------------------
// ADCS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 9
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0001 01 Rm Rdn` → 0x4140 base (op=0b0101). Add with
// carry-in from APSR.C: `Rdn = AddWithCarry(Rdn, Rm, pre.APSR.C)`.
// **First spec where the result depends on a pre-state flag.**
// Properties must read `pre.apsr.c` when computing the reference result.

fn setup_adcs(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

fn prop_adcs_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (expected, _, _) = add_with_carry_u32(pre.reg.r[rdn], pre.reg.r[rm], pre.reg.apsr.c);
    if post.reg.r[rdn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADCS result mismatch"))
    }
}

fn prop_adcs_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rdn], pre.reg.r[rm], pre.reg.apsr.c);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("ADCS N flag mismatch"))
    }
}

fn prop_adcs_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rdn], pre.reg.r[rm], pre.reg.apsr.c);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("ADCS Z flag mismatch"))
    }
}

fn prop_adcs_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rdn], pre.reg.r[rm], pre.reg.apsr.c);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new("ADCS C flag mismatch"))
    }
}

fn prop_adcs_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rdn], pre.reg.r[rm], pre.reg.apsr.c);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("ADCS V flag mismatch"))
    }
}

fn prop_adcs_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("ADCS PC did not advance by 2"))
    }
}

const ADCS_ENCODING: Encoding = Encoding {
    base: 0x0000_4140,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rdn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const ADCS_OPERANDS: &[OperandDef] = &[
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

const ADCS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn + Rm + pre.C",
        check: prop_adcs_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_adcs_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_adcs_flag_z,
    },
    Property {
        name: "C == unsigned_carry(Rdn + Rm + pre.C)",
        check: prop_adcs_flag_c,
    },
    Property {
        name: "V == signed_overflow(Rdn + Rm + pre.C)",
        check: prop_adcs_flag_v,
    },
    Property {
        name: "PC advances by 2",
        check: prop_adcs_pc_advance,
    },
];

/// RP2040 Thumb-16 `ADCS Rdn, Rm` (add with carry-in) specification.
pub const ADCS: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADCS (Thumb-16, 2-register)",
    encoding: ADCS_ENCODING,
    operands: ADCS_OPERANDS,
    setup: setup_adcs,
    execute: execute_thumb16,
    properties: ADCS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// SBCS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 9
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0001 10 Rm Rdn` → 0x4180 base (op=0b0110). Subtract
// with borrow-in: `Rdn = AddWithCarry(Rdn, !Rm, pre.APSR.C)`. ARM
// convention: pre.C=1 means "no borrow-in", pre.C=0 means "borrow-in".
// Same predicate shape as ADCS (result depends on pre.apsr.c).

fn setup_sbcs(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

fn prop_sbcs_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (expected, _, _) = add_with_carry_u32(pre.reg.r[rdn], !pre.reg.r[rm], pre.reg.apsr.c);
    if post.reg.r[rdn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SBCS result mismatch"))
    }
}

fn prop_sbcs_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rdn], !pre.reg.r[rm], pre.reg.apsr.c);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("SBCS N flag mismatch"))
    }
}

fn prop_sbcs_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rdn], !pre.reg.r[rm], pre.reg.apsr.c);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("SBCS Z flag mismatch"))
    }
}

fn prop_sbcs_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rdn], !pre.reg.r[rm], pre.reg.apsr.c);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBCS C flag mismatch (C=1 means no borrow)",
        ))
    }
}

fn prop_sbcs_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rdn], !pre.reg.r[rm], pre.reg.apsr.c);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("SBCS V flag mismatch"))
    }
}

fn prop_sbcs_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("SBCS PC did not advance by 2"))
    }
}

const SBCS_ENCODING: Encoding = Encoding {
    base: 0x0000_4180,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rdn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const SBCS_OPERANDS: &[OperandDef] = &[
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

const SBCS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn - Rm - (1 - pre.C)",
        check: prop_sbcs_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_sbcs_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_sbcs_flag_z,
    },
    Property {
        name: "C == !borrow(Rdn - Rm - !pre.C)",
        check: prop_sbcs_flag_c,
    },
    Property {
        name: "V == signed_overflow(Rdn - Rm - !pre.C)",
        check: prop_sbcs_flag_v,
    },
    Property {
        name: "PC advances by 2",
        check: prop_sbcs_pc_advance,
    },
];

/// RP2040 Thumb-16 `SBCS Rdn, Rm` (subtract with borrow-in) specification.
pub const SBCS: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBCS (Thumb-16, 2-register)",
    encoding: SBCS_ENCODING,
    operands: SBCS_OPERANDS,
    setup: setup_sbcs,
    execute: execute_thumb16,
    properties: SBCS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// RSBS Rd, Rn, #0 (Thumb-16, T1) — Phase S-2 Step 9
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0010 01 Rn Rd` → 0x4240 base (op=0b1001). Reverse
// subtract from zero — canonical negation: `Rd = 0 - Rn`, computed
// as `AddWithCarry(NOT(Rn), 0, 1)`. All 4 flags updated.
//
// Asymmetric operand layout like MVNS: Rd is destination-only
// (written but not read), Rn is the sole source. Operand vector is
// `[Rd, Rn, init_Rn]` — only one environment operand.

fn setup_rsbs(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[2] as u32;
}

fn prop_rsbs_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let (expected, _, _) = add_with_carry_u32(!pre.reg.r[rn], 0, true);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("RSBS result mismatch (expected 0 - Rn)"))
    }
}

fn prop_rsbs_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let (result, _, _) = add_with_carry_u32(!pre.reg.r[rn], 0, true);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("RSBS N flag mismatch"))
    }
}

fn prop_rsbs_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let (result, _, _) = add_with_carry_u32(!pre.reg.r[rn], 0, true);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("RSBS Z flag mismatch"))
    }
}

fn prop_rsbs_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let (_, carry, _) = add_with_carry_u32(!pre.reg.r[rn], 0, true);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new("RSBS C flag mismatch"))
    }
}

fn prop_rsbs_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let (_, _, overflow) = add_with_carry_u32(!pre.reg.r[rn], 0, true);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("RSBS V flag mismatch"))
    }
}

fn prop_rsbs_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("RSBS PC did not advance by 2"))
    }
}

const RSBS_ENCODING: Encoding = Encoding {
    base: 0x0000_4240,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rd",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const RSBS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    // Only one env operand — Rd is destination-only.
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const RSBS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == 0 - Rn",
        check: prop_rsbs_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_rsbs_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_rsbs_flag_z,
    },
    Property {
        name: "C from AddWithCarry(NOT(Rn), 0, 1)",
        check: prop_rsbs_flag_c,
    },
    Property {
        name: "V == signed_overflow(0 - Rn)",
        check: prop_rsbs_flag_v,
    },
    Property {
        name: "PC advances by 2",
        check: prop_rsbs_pc_advance,
    },
];

/// RP2040 Thumb-16 `RSBS Rd, Rn, #0` (NEG) specification.
pub const RSBS: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSBS (Thumb-16, NEG)",
    encoding: RSBS_ENCODING,
    operands: RSBS_OPERANDS,
    setup: setup_rsbs,
    execute: execute_thumb16,
    properties: RSBS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// MULS Rdn, Rm (Thumb-16, T1) — Phase S-2 Step 9
// ---------------------------------------------------------------------------
//
// Encoding: `0100 0011 01 Rm Rdn` → 0x4340 base (op=0b1101). 32x32→32
// multiply (low 32 bits of the product) with N/Z updated from the
// result. C and V are unchanged on Cortex-M0+ (per ARM ARM A8.8.114
// on ARMv6-M; the hot path confirms this by only calling `update_nz`).

fn setup_muls(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    setup_reg2(state, ops);
}

fn prop_muls_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let expected = pre.reg.r[rdn].wrapping_mul(pre.reg.r[rm]);
    if post.reg.r[rdn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MULS result mismatch"))
    }
}

fn prop_muls_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let result = pre.reg.r[rdn].wrapping_mul(pre.reg.r[rm]);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("MULS N flag mismatch"))
    }
}

fn prop_muls_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let rm = ops[1] as usize;
    let result = pre.reg.r[rdn].wrapping_mul(pre.reg.r[rm]);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("MULS Z flag mismatch"))
    }
}

fn prop_muls_flag_c_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MULS C flag changed (should be unchanged)",
        ))
    }
}

fn prop_muls_flag_v_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.v == pre.reg.apsr.v {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MULS V flag changed (should be unchanged)",
        ))
    }
}

fn prop_muls_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("MULS PC did not advance by 2"))
    }
}

const MULS_ENCODING: Encoding = Encoding {
    base: 0x0000_4340,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rdn",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rm",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
    ],
};

const MULS_OPERANDS: &[OperandDef] = &[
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

const MULS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn * Rm (mod 2^32)",
        check: prop_muls_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_muls_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_muls_flag_z,
    },
    Property {
        name: "C unchanged",
        check: prop_muls_flag_c_unchanged,
    },
    Property {
        name: "V unchanged",
        check: prop_muls_flag_v_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_muls_pc_advance,
    },
];

/// RP2040 Thumb-16 `MULS Rdn, Rm` (32x32→32 multiply) specification.
pub const MULS: InstructionSpec<CpuState> = InstructionSpec {
    name: "MULS (Thumb-16, 2-register)",
    encoding: MULS_ENCODING,
    operands: MULS_OPERANDS,
    setup: setup_muls,
    execute: execute_thumb16,
    properties: MULS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 10 — Thumb-16 shift (immediate) + add/sub (imm3)
// ---------------------------------------------------------------------------
//
// The register-form shifts were covered by Step 8 via the `shift_spec!`
// macro. Step 10 adds the **immediate-form** Thumb-16 shift encodings
// LSLS/LSRS/ASRS (T2/T1, top5 = 00000..00010) plus the 3-bit immediate
// add/sub T1 encodings ADDS/SUBS (top6 = 000111_0x / 000111_1x).
//
// Two new shapes vs. previous steps:
//
// 1. **Encoded Immediate operand** — `imm5` (5 bits at lsb=6) and
//    `imm3` (3 bits at lsb=6) are embedded in the instruction word.
//    The runner's `assemble_instruction_word` already handles this
//    uniformly with `OperandKind::Immediate { min, max }`; Phase S-2
//    Steps 1-9 only used register operands inside encodings, so these
//    specs are the first to exercise that code path.
//
// 2. **Shift-by-zero ambiguity in LSRS/ASRS imm5** — for LSRS and ASRS
//    the immediate value `0` means "shift by 32" (ARM ARM A8.8.64,
//    A8.8.12). The spec property resolves this with
//    `if imm5 == 0 { 32 } else { imm5 }` and then delegates to the
//    existing `bv::lsr_c_u32` / `bv::asr_c_u32` helpers, which already
//    handle shift amounts of 32 correctly (C = bit 31 / sign bit,
//    result = 0 or sign-extended -1). LSLS keeps the register-form
//    behavior unchanged: imm5=0 means "no shift, C preserved" — the
//    `bv::lsl_c_u32(value, 0)` contract returns `None` for C, which
//    the property resolves via `pre.apsr.c`.
//
// Operand layout for all 5 Step-10 specs is
// `[Rd (dst-only), <src_reg>, imm, init_src]`. Rd is never read
// (destination-only), so only one environment operand is needed for
// the source register. The shared setup helper below consolidates the
// "initialise the single source register" case.

/// Setup wrapper for Thumb-16 imm-form instructions with layout
/// `[Rd (dst-only), Src, imm, init_Src]`. Used by both shift-imm5 and
/// add/sub-imm3 specs. Matches the MVNS helper in spirit (Rd is not
/// touched, only the source is seeded), but the operand slice layout
/// is different: `init_Src` is at `ops[3]` here because of the
/// intervening `imm` at `ops[2]`.
fn setup_imm_form_src(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let src = ops[1] as usize;
    state.reg.r[src] = ops[3] as u32;
}

// ---------------------------------------------------------------------------
// LSLS Rd, Rm, #imm5 (Thumb-16 T2)
// ---------------------------------------------------------------------------
//
// Encoding: `00000 imm5[5] Rm[3] Rd[3]` → base 0x0000. Operation:
// `Rd = LSL_C(Rm, imm5); N/Z from result; C from shifter carry; V
// unchanged`. When `imm5 == 0`, `bv::lsl_c_u32` returns
// `(Rm, None)` — C is preserved, Rd = Rm (which is the "MOVS Rd, Rm"
// T1 encoding alias). The property resolves `None` via `pre.apsr.c`.

fn prop_lsls_imm5_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rm = ops[1] as usize;
    let imm5 = ops[2] as u32;
    let (expected, _) = lsl_c_u32(pre.reg.r[rm], imm5);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LSLS imm5 result mismatch"))
    }
}

fn prop_lsls_imm5_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[1] as usize;
    let imm5 = ops[2] as u32;
    let (result, _) = lsl_c_u32(pre.reg.r[rm], imm5);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("LSLS imm5 N flag mismatch"))
    }
}

fn prop_lsls_imm5_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[1] as usize;
    let imm5 = ops[2] as u32;
    let (result, _) = lsl_c_u32(pre.reg.r[rm], imm5);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("LSLS imm5 Z flag mismatch"))
    }
}

fn prop_lsls_imm5_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[1] as usize;
    let imm5 = ops[2] as u32;
    let (_, c_opt) = lsl_c_u32(pre.reg.r[rm], imm5);
    let expected_c = c_opt.unwrap_or(pre.reg.apsr.c);
    if post.reg.apsr.c == expected_c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LSLS imm5 C flag mismatch (imm5=0 should preserve C)",
        ))
    }
}

fn prop_lsls_imm5_flag_v_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.v == pre.reg.apsr.v {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LSLS imm5 V flag changed (should be unchanged)",
        ))
    }
}

fn prop_lsls_imm5_pc_advance(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("LSLS imm5 PC did not advance by 2"))
    }
}

const LSLS_IMM5_ENCODING: Encoding = Encoding {
    base: 0x0000_0000,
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
        OperandField {
            name: "imm5",
            bits: &[BitRange { lsb: 6, width: 5 }],
        },
    ],
};

const SHIFT_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const LSLS_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == LSL(Rm, imm5)",
        check: prop_lsls_imm5_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_lsls_imm5_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_lsls_imm5_flag_z,
    },
    Property {
        name: "C == shifter_carry(Rm, imm5) (preserved when imm5=0)",
        check: prop_lsls_imm5_flag_c,
    },
    Property {
        name: "V unchanged",
        check: prop_lsls_imm5_flag_v_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_lsls_imm5_pc_advance,
    },
];

/// RP2040 Thumb-16 `LSLS Rd, Rm, #imm5` (T2) specification.
pub const LSLS_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "LSLS (Thumb-16, immediate)",
    encoding: LSLS_IMM5_ENCODING,
    operands: SHIFT_IMM5_OPERANDS,
    setup: setup_imm_form_src,
    execute: execute_thumb16,
    properties: LSLS_IMM5_PROPERTIES,
};

// ---------------------------------------------------------------------------
// LSRS Rd, Rm, #imm5 (Thumb-16 T1)
// ---------------------------------------------------------------------------
//
// Encoding: `00001 imm5[5] Rm[3] Rd[3]` → base 0x0800. Operation:
// `shift = (imm5 == 0) ? 32 : imm5; Rd = LSR_C(Rm, shift); N/Z from
// result; C from shifter carry; V unchanged`. Unlike LSLS, imm5=0
// **never** preserves C — it always shifts by 32, making C = bit31(Rm)
// and result = 0.

/// Resolve Thumb-16 LSR/ASR imm5's `0 → 32` convention into the
/// effective shift amount fed to `bv::{lsr,asr}_c_u32`.
#[inline]
fn lsr_asr_imm5_effective_shift(imm5: u32) -> u32 {
    if imm5 == 0 { 32 } else { imm5 }
}

fn prop_lsrs_imm5_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rm = ops[1] as usize;
    let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
    let (expected, _) = lsr_c_u32(pre.reg.r[rm], shift);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LSRS imm5 result mismatch"))
    }
}

fn prop_lsrs_imm5_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[1] as usize;
    let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
    let (result, _) = lsr_c_u32(pre.reg.r[rm], shift);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("LSRS imm5 N flag mismatch"))
    }
}

fn prop_lsrs_imm5_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[1] as usize;
    let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
    let (result, _) = lsr_c_u32(pre.reg.r[rm], shift);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("LSRS imm5 Z flag mismatch"))
    }
}

fn prop_lsrs_imm5_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[1] as usize;
    let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
    // Effective shift is always >= 1 (imm5=0 → 32, imm5>0 → imm5),
    // so `lsr_c_u32` always returns `Some(c)` — `unwrap_or(pre.c)`
    // is defensive-only.
    let (_, c_opt) = lsr_c_u32(pre.reg.r[rm], shift);
    let expected_c = c_opt.unwrap_or(pre.reg.apsr.c);
    if post.reg.apsr.c == expected_c {
        Ok(())
    } else {
        Err(PropFailure::new("LSRS imm5 C flag mismatch"))
    }
}

fn prop_lsrs_imm5_flag_v_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.v == pre.reg.apsr.v {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LSRS imm5 V flag changed (should be unchanged)",
        ))
    }
}

fn prop_lsrs_imm5_pc_advance(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("LSRS imm5 PC did not advance by 2"))
    }
}

const LSRS_IMM5_ENCODING: Encoding = Encoding {
    base: 0x0000_0800,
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
        OperandField {
            name: "imm5",
            bits: &[BitRange { lsb: 6, width: 5 }],
        },
    ],
};

const LSRS_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == LSR(Rm, imm5 or 32)",
        check: prop_lsrs_imm5_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_lsrs_imm5_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_lsrs_imm5_flag_z,
    },
    Property {
        name: "C == shifter_carry",
        check: prop_lsrs_imm5_flag_c,
    },
    Property {
        name: "V unchanged",
        check: prop_lsrs_imm5_flag_v_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_lsrs_imm5_pc_advance,
    },
];

/// RP2040 Thumb-16 `LSRS Rd, Rm, #imm5` (T1) specification.
pub const LSRS_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "LSRS (Thumb-16, immediate)",
    encoding: LSRS_IMM5_ENCODING,
    operands: SHIFT_IMM5_OPERANDS,
    setup: setup_imm_form_src,
    execute: execute_thumb16,
    properties: LSRS_IMM5_PROPERTIES,
};

// ---------------------------------------------------------------------------
// ASRS Rd, Rm, #imm5 (Thumb-16 T1)
// ---------------------------------------------------------------------------
//
// Encoding: `00010 imm5[5] Rm[3] Rd[3]` → base 0x1000. Same
// "imm5==0 → shift by 32" convention as LSRS, but with arithmetic
// shift semantics: the result is sign-extended, so shift-by-32 yields
// all-ones (negative Rm) or zero (positive Rm), and C = bit31(Rm).

fn prop_asrs_imm5_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rm = ops[1] as usize;
    let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
    let (expected, _) = asr_c_u32(pre.reg.r[rm], shift);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ASRS imm5 result mismatch"))
    }
}

fn prop_asrs_imm5_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[1] as usize;
    let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
    let (result, _) = asr_c_u32(pre.reg.r[rm], shift);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("ASRS imm5 N flag mismatch"))
    }
}

fn prop_asrs_imm5_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[1] as usize;
    let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
    let (result, _) = asr_c_u32(pre.reg.r[rm], shift);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("ASRS imm5 Z flag mismatch"))
    }
}

fn prop_asrs_imm5_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[1] as usize;
    let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
    let (_, c_opt) = asr_c_u32(pre.reg.r[rm], shift);
    let expected_c = c_opt.unwrap_or(pre.reg.apsr.c);
    if post.reg.apsr.c == expected_c {
        Ok(())
    } else {
        Err(PropFailure::new("ASRS imm5 C flag mismatch"))
    }
}

fn prop_asrs_imm5_flag_v_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.v == pre.reg.apsr.v {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ASRS imm5 V flag changed (should be unchanged)",
        ))
    }
}

fn prop_asrs_imm5_pc_advance(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("ASRS imm5 PC did not advance by 2"))
    }
}

const ASRS_IMM5_ENCODING: Encoding = Encoding {
    base: 0x0000_1000,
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
        OperandField {
            name: "imm5",
            bits: &[BitRange { lsb: 6, width: 5 }],
        },
    ],
};

const ASRS_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == ASR(Rm, imm5 or 32)",
        check: prop_asrs_imm5_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_asrs_imm5_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_asrs_imm5_flag_z,
    },
    Property {
        name: "C == shifter_carry",
        check: prop_asrs_imm5_flag_c,
    },
    Property {
        name: "V unchanged",
        check: prop_asrs_imm5_flag_v_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_asrs_imm5_pc_advance,
    },
];

/// RP2040 Thumb-16 `ASRS Rd, Rm, #imm5` (T1) specification.
pub const ASRS_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "ASRS (Thumb-16, immediate)",
    encoding: ASRS_IMM5_ENCODING,
    operands: SHIFT_IMM5_OPERANDS,
    setup: setup_imm_form_src,
    execute: execute_thumb16,
    properties: ASRS_IMM5_PROPERTIES,
};

// ---------------------------------------------------------------------------
// ADDS Rd, Rn, #imm3 (Thumb-16 T1)
// ---------------------------------------------------------------------------
//
// Encoding: `00011_10_imm3[3] Rn[3] Rd[3]` → base 0x1C00. Operation:
// `Rd = AddWithCarry(Rn, imm3, 0); NZCV from result`. Same predicate
// shape as ADDS_REG3 but the second operand is a zero-extended 3-bit
// immediate instead of Rm. Operand layout `[Rd, Rn, imm3, init_Rn]`.

fn prop_adds_imm3_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm3 = ops[2] as u32;
    let (expected, _, _) = add_with_carry_u32(pre.reg.r[rn], imm3, false);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm3 result mismatch"))
    }
}

fn prop_adds_imm3_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm3 = ops[2] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], imm3, false);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm3 N flag mismatch"))
    }
}

fn prop_adds_imm3_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm3 = ops[2] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], imm3, false);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm3 Z flag mismatch"))
    }
}

fn prop_adds_imm3_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm3 = ops[2] as u32;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rn], imm3, false);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm3 C flag mismatch"))
    }
}

fn prop_adds_imm3_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm3 = ops[2] as u32;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rn], imm3, false);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm3 V flag mismatch"))
    }
}

fn prop_adds_imm3_pc_advance(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm3 PC did not advance by 2"))
    }
}

const ADDS_IMM3_ENCODING: Encoding = Encoding {
    base: 0x0000_1C00,
    width: 2,
    operand_fields: &[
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
    ],
};

const ADD_SUB_IMM3_OPERANDS: &[OperandDef] = &[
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

const ADDS_IMM3_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rn + imm3",
        check: prop_adds_imm3_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_adds_imm3_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_adds_imm3_flag_z,
    },
    Property {
        name: "C == unsigned_overflow(Rn + imm3)",
        check: prop_adds_imm3_flag_c,
    },
    Property {
        name: "V == signed_overflow(Rn + imm3)",
        check: prop_adds_imm3_flag_v,
    },
    Property {
        name: "PC advances by 2",
        check: prop_adds_imm3_pc_advance,
    },
];

/// RP2040 Thumb-16 `ADDS Rd, Rn, #imm3` (T1) specification.
pub const ADDS_IMM3: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS (Thumb-16, imm3)",
    encoding: ADDS_IMM3_ENCODING,
    operands: ADD_SUB_IMM3_OPERANDS,
    setup: setup_imm_form_src,
    execute: execute_thumb16,
    properties: ADDS_IMM3_PROPERTIES,
};

// ---------------------------------------------------------------------------
// SUBS Rd, Rn, #imm3 (Thumb-16 T1)
// ---------------------------------------------------------------------------
//
// Encoding: `00011_11_imm3[3] Rn[3] Rd[3]` → base 0x1E00. Operation:
// `Rd = AddWithCarry(Rn, NOT(imm3), 1); NZCV from result`. ARM
// "no-borrow" C convention (C=1 when the subtraction did NOT
// underflow). Same predicate shape as SUBS_REG3.

fn prop_subs_imm3_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm3 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm3);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS imm3 result mismatch"))
    }
}

fn prop_subs_imm3_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm3 = ops[2] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], !imm3, true);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS imm3 N flag mismatch"))
    }
}

fn prop_subs_imm3_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm3 = ops[2] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], !imm3, true);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS imm3 Z flag mismatch"))
    }
}

fn prop_subs_imm3_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm3 = ops[2] as u32;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rn], !imm3, true);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUBS imm3 C flag mismatch (C=1 means no borrow)",
        ))
    }
}

fn prop_subs_imm3_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm3 = ops[2] as u32;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rn], !imm3, true);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS imm3 V flag mismatch"))
    }
}

fn prop_subs_imm3_pc_advance(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS imm3 PC did not advance by 2"))
    }
}

const SUBS_IMM3_ENCODING: Encoding = Encoding {
    base: 0x0000_1E00,
    width: 2,
    operand_fields: &[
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
    ],
};

const SUBS_IMM3_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rn - imm3",
        check: prop_subs_imm3_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_subs_imm3_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_subs_imm3_flag_z,
    },
    Property {
        name: "C == !borrow(Rn - imm3) (ARM convention)",
        check: prop_subs_imm3_flag_c,
    },
    Property {
        name: "V == signed_overflow(Rn - imm3)",
        check: prop_subs_imm3_flag_v,
    },
    Property {
        name: "PC advances by 2",
        check: prop_subs_imm3_pc_advance,
    },
];

/// RP2040 Thumb-16 `SUBS Rd, Rn, #imm3` (T1) specification.
pub const SUBS_IMM3: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS (Thumb-16, imm3)",
    encoding: SUBS_IMM3_ENCODING,
    operands: ADD_SUB_IMM3_OPERANDS,
    setup: setup_imm_form_src,
    execute: execute_thumb16,
    properties: SUBS_IMM3_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 11 — Thumb-16 MOV/CMP/ADD/SUB (imm8)
// ---------------------------------------------------------------------------
//
// Encoding family: `001 op[2] Rdn[3] imm8[8]` where
//   `op = 00` → MOVS (base 0x2000)
//   `op = 01` → CMP  (base 0x2800, flag-only)
//   `op = 10` → ADDS (base 0x3000)
//   `op = 11` → SUBS (base 0x3800)
//
// All four share the field layout `{ Rdn: [8..10], imm8: [0..7] }`
// but the operand *application* differs:
//
// * **MOVS imm8** has only 2 operands (`Rd`, `imm8`). `Rd` is
//   destination-only — no init needed — so there is no environment
//   operand at all. This is the first Phase S spec with an empty
//   environment tail. Also: N is **structurally false** for MOVS
//   imm8 (imm8 ≤ 0xFF → bit31 = 0), and C/V are unchanged.
// * **CMP imm8** is flag-only. Operand layout `[Rn, imm8, init_Rn]`.
//   Reference formula is the same as CMP reg: `AddWithCarry(Rn,
//   NOT(imm8), 1)` (ARM "no-borrow" C). Rn must not be written.
// * **ADDS/SUBS imm8** are 2-operand in ARM sense (same register is
//   both source and destination), distinct from ADDS/SUBS imm3's
//   3-register (Rd, Rn, imm3) form. Operand layout
//   `[Rdn, imm8, init_Rdn]`.
//
// Shared field layout:
const IMM8_FORM_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rdn",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

/// Setup for CMP/ADDS/SUBS imm8: seed the source register (`Rdn` or
/// `Rn`, depending on the mnemonic) from the environment operand at
/// `ops[2]`. `Rdn` itself is at `ops[0]` and is an encoded register
/// index (0-7). No-op for MOVS imm8 (which has no environment
/// operand) — see [`setup_noop_imm8`].
fn setup_imm8_form_rdn(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rdn = ops[0] as usize;
    state.reg.r[rdn] = ops[2] as u32;
}

/// No-op setup for MOVS imm8: `Rd` is destination-only (overwritten
/// unconditionally by the instruction), so there is nothing for
/// setup to seed.
fn setup_noop_imm8(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

// ---------------------------------------------------------------------------
// MOVS Rd, #imm8 (Thumb-16 T1)
// ---------------------------------------------------------------------------
//
// Encoding: `00100 Rd[3] imm8[8]` → base 0x2000. Operation:
// `Rd = ZeroExtend(imm8, 32); N = 0; Z = (imm8 == 0); C, V unchanged`.
// (ARM ARM A8.8.102.)

fn prop_movs_imm8_result(_: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let imm8 = ops[1] as u32;
    if post.reg.r[rd] == imm8 {
        Ok(())
    } else {
        Err(PropFailure::new("MOVS imm8 result mismatch"))
    }
}

fn prop_movs_imm8_flag_n(_: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    // imm8 ≤ 0xFF so bit31 is always 0 → N must always be false.
    if !post.reg.apsr.n {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MOVS imm8 N must always be false (imm8 ≤ 0xFF)",
        ))
    }
}

fn prop_movs_imm8_flag_z(_: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let imm8 = ops[1] as u32;
    if post.reg.apsr.z == (imm8 == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("MOVS imm8 Z flag mismatch"))
    }
}

fn prop_movs_imm8_flag_c_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MOVS imm8 C flag changed (should be unchanged)",
        ))
    }
}

fn prop_movs_imm8_flag_v_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.v == pre.reg.apsr.v {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MOVS imm8 V flag changed (should be unchanged)",
        ))
    }
}

fn prop_movs_imm8_pc_advance(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("MOVS imm8 PC did not advance by 2"))
    }
}

const MOVS_IMM8_ENCODING: Encoding = Encoding {
    base: 0x0000_2000,
    width: 2,
    operand_fields: IMM8_FORM_FIELDS,
};

const MOVS_IMM8_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rdn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const MOVS_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == imm8",
        check: prop_movs_imm8_result,
    },
    Property {
        name: "N == false (imm8 ≤ 0xFF)",
        check: prop_movs_imm8_flag_n,
    },
    Property {
        name: "Z == (imm8 == 0)",
        check: prop_movs_imm8_flag_z,
    },
    Property {
        name: "C unchanged",
        check: prop_movs_imm8_flag_c_unchanged,
    },
    Property {
        name: "V unchanged",
        check: prop_movs_imm8_flag_v_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_movs_imm8_pc_advance,
    },
];

/// RP2040 Thumb-16 `MOVS Rd, #imm8` (T1) specification.
pub const MOVS_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOVS (Thumb-16, imm8)",
    encoding: MOVS_IMM8_ENCODING,
    operands: MOVS_IMM8_OPERANDS,
    setup: setup_noop_imm8,
    execute: execute_thumb16,
    properties: MOVS_IMM8_PROPERTIES,
};

// ---------------------------------------------------------------------------
// CMP Rn, #imm8 (Thumb-16 T1) — flag-only
// ---------------------------------------------------------------------------
//
// Encoding: `00101 Rn[3] imm8[8]` → base 0x2800. Operation:
// `(result, C, V) = AddWithCarry(Rn, NOT(imm8), 1);
// N, Z from result; Rn unchanged`. Same flag semantics as CMP reg
// (Step 6) but with an 8-bit immediate instead of a register operand.

fn prop_cmp_imm8_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], !imm8, true);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("CMP imm8 N flag mismatch"))
    }
}

fn prop_cmp_imm8_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], !imm8, true);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("CMP imm8 Z flag mismatch"))
    }
}

fn prop_cmp_imm8_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rn], !imm8, true);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new(
            "CMP imm8 C flag mismatch (C=1 means no borrow)",
        ))
    }
}

fn prop_cmp_imm8_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rn], !imm8, true);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("CMP imm8 V flag mismatch"))
    }
}

fn prop_cmp_imm8_rn_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "CMP imm8 must not write Rn (flag-only op)",
        ))
    }
}

fn prop_cmp_imm8_pc_advance(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("CMP imm8 PC did not advance by 2"))
    }
}

const CMP_IMM8_ENCODING: Encoding = Encoding {
    base: 0x0000_2800,
    width: 2,
    operand_fields: IMM8_FORM_FIELDS,
};

/// Operand layout shared by CMP/ADDS/SUBS imm8:
/// `[Rdn(encoded reg), imm8(encoded), init_Rdn(env u32)]`.
const IMM8_FORM_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rdn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_Rdn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const CMP_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn - imm8)",
        check: prop_cmp_imm8_flag_n,
    },
    Property {
        name: "Z == (Rn - imm8 == 0)",
        check: prop_cmp_imm8_flag_z,
    },
    Property {
        name: "C == !borrow(Rn - imm8) (ARM convention)",
        check: prop_cmp_imm8_flag_c,
    },
    Property {
        name: "V == signed_overflow(Rn - imm8)",
        check: prop_cmp_imm8_flag_v,
    },
    Property {
        name: "Rn unchanged (flag-only)",
        check: prop_cmp_imm8_rn_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_cmp_imm8_pc_advance,
    },
];

/// RP2040 Thumb-16 `CMP Rn, #imm8` (T1) specification.
pub const CMP_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP (Thumb-16, imm8)",
    encoding: CMP_IMM8_ENCODING,
    operands: IMM8_FORM_OPERANDS,
    setup: setup_imm8_form_rdn,
    execute: execute_thumb16,
    properties: CMP_IMM8_PROPERTIES,
};

// ---------------------------------------------------------------------------
// ADDS Rdn, #imm8 (Thumb-16 T2)
// ---------------------------------------------------------------------------
//
// Encoding: `00110 Rdn[3] imm8[8]` → base 0x3000. Operation:
// `Rdn = AddWithCarry(Rdn, imm8, 0); NZCV from result`. Distinct
// from ADDS imm3 (which uses 3-register layout `Rd, Rn, imm3`):
// here the destination and source are the same register.

fn prop_adds_imm8_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (expected, _, _) = add_with_carry_u32(pre.reg.r[rdn], imm8, false);
    if post.reg.r[rdn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm8 result mismatch"))
    }
}

fn prop_adds_imm8_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rdn], imm8, false);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm8 N flag mismatch"))
    }
}

fn prop_adds_imm8_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rdn], imm8, false);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm8 Z flag mismatch"))
    }
}

fn prop_adds_imm8_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rdn], imm8, false);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm8 C flag mismatch"))
    }
}

fn prop_adds_imm8_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rdn], imm8, false);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm8 V flag mismatch"))
    }
}

fn prop_adds_imm8_pc_advance(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm8 PC did not advance by 2"))
    }
}

const ADDS_IMM8_ENCODING: Encoding = Encoding {
    base: 0x0000_3000,
    width: 2,
    operand_fields: IMM8_FORM_FIELDS,
};

const ADDS_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn + imm8",
        check: prop_adds_imm8_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_adds_imm8_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_adds_imm8_flag_z,
    },
    Property {
        name: "C == unsigned_overflow(Rdn + imm8)",
        check: prop_adds_imm8_flag_c,
    },
    Property {
        name: "V == signed_overflow(Rdn + imm8)",
        check: prop_adds_imm8_flag_v,
    },
    Property {
        name: "PC advances by 2",
        check: prop_adds_imm8_pc_advance,
    },
];

/// RP2040 Thumb-16 `ADDS Rdn, #imm8` (T2) specification.
pub const ADDS_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS (Thumb-16, imm8)",
    encoding: ADDS_IMM8_ENCODING,
    operands: IMM8_FORM_OPERANDS,
    setup: setup_imm8_form_rdn,
    execute: execute_thumb16,
    properties: ADDS_IMM8_PROPERTIES,
};

// ---------------------------------------------------------------------------
// SUBS Rdn, #imm8 (Thumb-16 T2)
// ---------------------------------------------------------------------------
//
// Encoding: `00111 Rdn[3] imm8[8]` → base 0x3800. Operation:
// `Rdn = AddWithCarry(Rdn, NOT(imm8), 1); NZCV from result`.
// ARM "no-borrow" C convention (C=1 when the subtraction did not
// underflow). Same shape as SUBS imm3 but with a larger immediate
// and 2-operand Rdn layout.

fn prop_subs_imm8_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let expected = pre.reg.r[rdn].wrapping_sub(imm8);
    if post.reg.r[rdn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS imm8 result mismatch"))
    }
}

fn prop_subs_imm8_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rdn], !imm8, true);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS imm8 N flag mismatch"))
    }
}

fn prop_subs_imm8_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rdn], !imm8, true);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS imm8 Z flag mismatch"))
    }
}

fn prop_subs_imm8_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rdn], !imm8, true);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUBS imm8 C flag mismatch (C=1 means no borrow)",
        ))
    }
}

fn prop_subs_imm8_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rdn], !imm8, true);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS imm8 V flag mismatch"))
    }
}

fn prop_subs_imm8_pc_advance(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS imm8 PC did not advance by 2"))
    }
}

const SUBS_IMM8_ENCODING: Encoding = Encoding {
    base: 0x0000_3800,
    width: 2,
    operand_fields: IMM8_FORM_FIELDS,
};

const SUBS_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn - imm8",
        check: prop_subs_imm8_result,
    },
    Property {
        name: "N == bit31(result)",
        check: prop_subs_imm8_flag_n,
    },
    Property {
        name: "Z == (result == 0)",
        check: prop_subs_imm8_flag_z,
    },
    Property {
        name: "C == !borrow(Rdn - imm8) (ARM convention)",
        check: prop_subs_imm8_flag_c,
    },
    Property {
        name: "V == signed_overflow(Rdn - imm8)",
        check: prop_subs_imm8_flag_v,
    },
    Property {
        name: "PC advances by 2",
        check: prop_subs_imm8_pc_advance,
    },
];

/// RP2040 Thumb-16 `SUBS Rdn, #imm8` (T2) specification.
pub const SUBS_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS (Thumb-16, imm8)",
    encoding: SUBS_IMM8_ENCODING,
    operands: IMM8_FORM_OPERANDS,
    setup: setup_imm8_form_rdn,
    execute: execute_thumb16,
    properties: SUBS_IMM8_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 12 — Thumb-16 LDR Rt, [Rn, #imm5] (T1)
// ---------------------------------------------------------------------------
//
// First memory-touching Layer 1 spec. Encoding:
// `01101 imm5[5] Rn[3] Rt[3]` → base 0x6800 (top5 = 0b01101,
// decode.rs:474-484 `is_load=true`). Effective address is
// `Rn + imm5 * 4` (word-aligned, 32-bit access). Operation:
// `Rt = memory[Rn + imm5 * 4]; Rn unchanged (unless Rt == Rn);
//  NZCV unchanged; PC += 2`.
//
// # New shape: memory-seeding setup
//
// This is the first Phase S-2 spec whose setup writes to the
// `MockBus` via the environment operand `init_mem_value`. The
// runner already passes `&mut MockBus` to `SetupFn<S>`, so the
// spec can pre-populate the effective address before execute runs.
// No framework extension needed for loads — the loaded value is
// determined entirely by `init_mem_value` which the property
// already knows from the operand slice.
//
// Stores (STR / STRB / STRH) are a **different** shape: verifying
// that the instruction wrote to memory requires *post-bus*
// observation, which the current property signature
// (`fn(&S, &S, &[u64])`) cannot express. Store specs will be added
// in a follow-up step after the runner is extended to snapshot the
// pre- and post-execute bus state.
//
// # Rn base placement
//
// The runner's `init_rp2040_state()` helper sets `pc` to the base
// of the MockBus RAM window (`RUNNER_RAM_BASE = 0x2000_0000`,
// `RUNNER_RAM_SIZE = 0x4000`). The instruction word occupies
// bytes `[pc, pc+2)` there. Setup places `Rn = pc + 0x1000`,
// putting the effective address `Rn + imm5*4` for any `imm5 ∈
// [0, 31]` in the range `[pc+0x1000, pc+0x107C]` — well away from
// the fetch window and safely inside the 16 KiB RAM window.
//
// # Aliasing (Rt == Rn)
//
// ARM ARM A8.8.62 declares `LDR (immediate) T1` UNPREDICTABLE when
// `t == n`, but RP2040's implementation does the natural thing:
// the load completes first, then the shared register is written
// with the loaded value. Our "result == loaded value" property
// holds under aliasing. The "Rn unchanged" property is skipped
// when `rt == rn` (the shared physical register visibly contains
// `init_mem_value` post-execute, not `rn_base`).

// Operand slice indices for LDR_IMM5 (`[Rt, Rn, imm5, init_mem_value]`).
// Named constants future-proof the setup/property helpers against
// operand-order reshuffling.
const LDR_IMM5_OP_RT: usize = 0;
const LDR_IMM5_OP_RN: usize = 1;
const LDR_IMM5_OP_IMM5: usize = 2;
const LDR_IMM5_OP_INIT_MEM: usize = 3;

/// Byte offset from `state.reg.pc` at which setup anchors the base
/// register `Rn`. Chosen so that `Rn + imm5*4` for any `imm5 ∈ [0,
/// 31]` lands well clear of the instruction word at `pc` and stays
/// safely inside the runner's 16 KiB RAM window (`pc + 0x107C` is
/// the maximum effective address; the window runs to `pc + 0x4000`).
const LDR_IMM5_RN_BASE_OFFSET: u32 = 0x1000;

/// Setup for LDR Rt, [Rn, #imm5]: seed Rn with a safe base
/// (`pc + LDR_IMM5_RN_BASE_OFFSET`) and pre-write `init_mem_value`
/// at the effective address the instruction will read.
fn setup_ldr_imm5(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[LDR_IMM5_OP_RN] as usize;
    let imm5 = ops[LDR_IMM5_OP_IMM5] as u32;
    let init_mem_value = ops[LDR_IMM5_OP_INIT_MEM] as u32;

    // Anchor the base register at `pc + LDR_IMM5_RN_BASE_OFFSET`. The
    // runner sets pc to the RAM window base before calling setup, so
    // this lands well clear of the instruction word while staying
    // inside the window.
    let rn_base = state.reg.pc.wrapping_add(LDR_IMM5_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;

    let effective_addr = rn_base.wrapping_add(imm5 * 4);
    // Explicit window invariant: the effective address is at most
    // `pc + LDR_IMM5_RN_BASE_OFFSET + 31 * 4 = pc + 0x107C`, well
    // inside the runner's 16 KiB RAM window at `pc`. Word alignment
    // is also guaranteed: `rn_base` and `imm5*4` are both 4-byte
    // aligned. A failure here indicates the runner's RAM window
    // shrank below 0x1080 bytes or the base offset convention changed.
    debug_assert!(
        (effective_addr - state.reg.pc) < 0x1080,
        "setup_ldr_imm5: effective_addr outside expected 16 KiB RAM window"
    );
    debug_assert_eq!(
        effective_addr % 4,
        0,
        "setup_ldr_imm5: effective_addr must be word-aligned"
    );
    bus.write32(&(), effective_addr, init_mem_value)
        .expect("setup_ldr_imm5: MockBus write32 inside the RAM window must succeed");
}

fn prop_ldr_imm5_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[LDR_IMM5_OP_RT] as usize;
    let init_mem_value = ops[LDR_IMM5_OP_INIT_MEM] as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR imm5 Rt != memory[Rn + imm5*4] (result mismatch)",
        ))
    }
}

/// `Rn` must be unchanged by LDR imm5, *except* when `Rt == Rn` —
/// ARM declares that case UNPREDICTABLE, and RP2040 writes the
/// loaded value into the shared register. The property silently
/// passes in the aliased case; `prop_ldr_imm5_result` still
/// provides coverage (the loaded value is asserted regardless).
fn prop_ldr_imm5_rn_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[LDR_IMM5_OP_RT] as usize;
    let rn = ops[LDR_IMM5_OP_RN] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new("LDR imm5 must not modify Rn (Rt != Rn)"))
    }
}

fn prop_ldr_imm5_flags_unchanged(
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
        Err(PropFailure::new("LDR imm5 must not touch any APSR flag"))
    }
}

fn prop_ldr_imm5_pc_advance(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("LDR imm5 PC did not advance by 2"))
    }
}

const LDR_IMM5_ENCODING: Encoding = Encoding {
    base: 0x0000_6800,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rt",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
        OperandField {
            name: "imm5",
            bits: &[BitRange { lsb: 6, width: 5 }],
        },
    ],
};

const LDR_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    // Environment operand: the u32 value that setup pre-writes at
    // the effective address `Rn + imm5*4`. This is the value the
    // property expects to see in `Rt` post-execute.
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const LDR_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Rn + imm5*4]",
        check: prop_ldr_imm5_result,
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: prop_ldr_imm5_rn_unchanged,
    },
    Property {
        name: "NZCV unchanged (LDR is flag-neutral)",
        check: prop_ldr_imm5_flags_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_ldr_imm5_pc_advance,
    },
];

/// RP2040 Thumb-16 `LDR Rt, [Rn, #imm5]` (T1) specification.
///
/// First memory-touching Phase S-2 spec. Setup pre-writes the
/// expected value to the bus; the property asserts `Rt` received
/// it. Flags and (when `Rt != Rn`) `Rn` are unchanged.
pub const LDR_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, imm5)",
    encoding: LDR_IMM5_ENCODING,
    operands: LDR_IMM5_OPERANDS,
    setup: setup_ldr_imm5,
    execute: execute_thumb16,
    properties: LDR_IMM5_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 13 — LDR literal + LDR [SP, #imm8]
// ---------------------------------------------------------------------------
//
// Two more load variants using the memory-seeding setup pattern from
// Step 12. Both share the Rt + imm8 encoding field layout, and both
// have no explicit base register in the encoding — the base is
// implicit (PC for literal, SP for SP-relative).
//
// Encoding field layout (shared by LDR literal and LDR SP-relative):
//   `Rt` at bits [10:8] (3 bits), `imm8` at bits [7:0] (8 bits).
// This differs from LDR imm5's `Rt` at [2:0] and `Rn` at [5:3].
const LDR_PC_SP_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

/// Operand layout for LDR literal and LDR SP-relative:
/// `[Rt(encoded), imm8(encoded), init_mem_value(env)]`.
/// No explicit base register operand — the base is implicit (PC or
/// SP), so only one environment operand (the loaded-value seed) is
/// needed. This is simpler than LDR imm5's 4-operand layout.
const LDR_PC_SP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

// Operand indices for LDR literal / LDR SP-relative.
const LDR_PC_SP_OP_RT: usize = 0;
const LDR_PC_SP_OP_IMM8: usize = 1;
const LDR_PC_SP_OP_INIT_MEM: usize = 2;

// ---------------------------------------------------------------------------
// LDR Rt, [PC, #imm8] (Thumb-16 T1) — literal (PC-relative)
// ---------------------------------------------------------------------------
//
// Encoding: `01001 Rt[3] imm8[8]` → base 0x4800. Effective address:
// `Align(PC+4, 4) + imm8 * 4` (ARM ARM A8.8.63). The Thumb pipeline
// offset `PC+4` is the "architectural PC" (2 instructions ahead);
// the alignment mask (`& !3`) makes the base word-aligned regardless
// of the instruction's halfword alignment.
//
// In the runner, `state.reg.pc = RUNNER_RAM_BASE` (always
// word-aligned), so `base_pc = pc + 4 & !3 = pc + 4`. Max
// effective_addr = `pc + 4 + 255*4 = pc + 1024`, safely inside the
// 16 KiB RAM window.

/// Setup for LDR literal: pre-write `init_mem_value` at the
/// effective address `Align(PC+4, 4) + imm8*4`. No register is
/// seeded — the base is implicit PC.
fn setup_ldr_literal(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm8 = ops[LDR_PC_SP_OP_IMM8] as u32;
    let init_mem_value = ops[LDR_PC_SP_OP_INIT_MEM] as u32;

    // Mirror the SUT's `literal_base_pc()` formula.
    let base_pc = state.reg.pc.wrapping_add(4) & !3;
    let effective_addr = base_pc.wrapping_add(imm8 * 4);

    debug_assert!(
        (effective_addr - state.reg.pc) < 0x4000,
        "setup_ldr_literal: effective_addr outside RAM window"
    );
    debug_assert_eq!(
        effective_addr % 4,
        0,
        "setup_ldr_literal: effective_addr must be word-aligned"
    );
    bus.write32(&(), effective_addr, init_mem_value)
        .expect("setup_ldr_literal: MockBus write32 must succeed");
}

fn prop_ldr_literal_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[LDR_PC_SP_OP_RT] as usize;
    let init_mem_value = ops[LDR_PC_SP_OP_INIT_MEM] as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR literal Rt != memory[Align(PC+4,4) + imm8*4]",
        ))
    }
}

fn prop_ldr_literal_flags_unchanged(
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
        Err(PropFailure::new("LDR literal must not touch any APSR flag"))
    }
}

fn prop_ldr_literal_pc_advance(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("LDR literal PC did not advance by 2"))
    }
}

const LDR_LITERAL_ENCODING: Encoding = Encoding {
    base: 0x0000_4800,
    width: 2,
    operand_fields: LDR_PC_SP_FIELDS,
};

const LDR_LITERAL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Align(PC+4,4) + imm8*4]",
        check: prop_ldr_literal_result,
    },
    Property {
        name: "NZCV unchanged",
        check: prop_ldr_literal_flags_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_ldr_literal_pc_advance,
    },
];

/// RP2040 Thumb-16 `LDR Rt, [PC, #imm8]` (T1, literal) spec.
///
/// PC-relative 32-bit load. Setup pre-writes the expected value at
/// `Align(PC+4, 4) + imm8*4`. Flags are untouched.
pub const LDR_LITERAL: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, literal)",
    encoding: LDR_LITERAL_ENCODING,
    operands: LDR_PC_SP_OPERANDS,
    setup: setup_ldr_literal,
    execute: execute_thumb16,
    properties: LDR_LITERAL_PROPERTIES,
};

// ---------------------------------------------------------------------------
// LDR Rt, [SP, #imm8] (Thumb-16 T2) — SP-relative
// ---------------------------------------------------------------------------
//
// Encoding: `10011 Rt[3] imm8[8]` → base 0x9800. Effective address:
// `SP + imm8 * 4` (ARM ARM A8.8.64). SP is read via
// `state.sp()` which returns `sp_main` in Thread mode with
// CONTROL.SPSEL = 0 (the default CpuState configuration).
//
// # SP override
//
// `init_rp2040_state()` sets `sp_main = RUNNER_RAM_BASE + 0x4000`,
// which is the **top** of the 16 KiB MockBus window — any
// `SP + imm8*4` with imm8 > 0 would access out-of-bounds memory.
// Setup must override SP to a safe interior base. We choose
// `pc + 0x2000` (halfway through the window); the maximum effective
// address is then `pc + 0x2000 + 255*4 = pc + 0x23FC`, safely
// inside the window.

/// Byte offset from `state.reg.pc` at which setup anchors SP for
/// the LDR SP-relative spec.
const LDR_SP_BASE_OFFSET: u32 = 0x2000;

/// Setup for LDR Rt, [SP, #imm8]: override SP to a safe base
/// (`pc + LDR_SP_BASE_OFFSET`) and pre-write `init_mem_value` at
/// the effective address.
fn setup_ldr_sp_imm8(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm8 = ops[LDR_PC_SP_OP_IMM8] as u32;
    let init_mem_value = ops[LDR_PC_SP_OP_INIT_MEM] as u32;

    let sp_base = state.reg.pc.wrapping_add(LDR_SP_BASE_OFFSET);
    state.reg.sp_main = sp_base;

    let effective_addr = sp_base.wrapping_add(imm8 * 4);
    debug_assert!(
        (effective_addr - state.reg.pc) < 0x4000,
        "setup_ldr_sp_imm8: effective_addr outside RAM window"
    );
    debug_assert_eq!(
        effective_addr % 4,
        0,
        "setup_ldr_sp_imm8: effective_addr must be word-aligned"
    );
    bus.write32(&(), effective_addr, init_mem_value)
        .expect("setup_ldr_sp_imm8: MockBus write32 must succeed");
}

fn prop_ldr_sp_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[LDR_PC_SP_OP_RT] as usize;
    let init_mem_value = ops[LDR_PC_SP_OP_INIT_MEM] as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new("LDR [SP] Rt != memory[SP + imm8*4]"))
    }
}

/// SP must not be modified by LDR SP-relative. Rt is in 0..7, so
/// `write_reg(rt, value)` writes r[rt] (a GPR), never SP (r13).
fn prop_ldr_sp_sp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.sp() == pre.reg.sp() {
        Ok(())
    } else {
        Err(PropFailure::new("LDR [SP] must not modify SP"))
    }
}

fn prop_ldr_sp_flags_unchanged(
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
        Err(PropFailure::new("LDR [SP] must not touch any APSR flag"))
    }
}

fn prop_ldr_sp_pc_advance(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("LDR [SP] PC did not advance by 2"))
    }
}

const LDR_SP_IMM8_ENCODING: Encoding = Encoding {
    base: 0x0000_9800,
    width: 2,
    operand_fields: LDR_PC_SP_FIELDS,
};

const LDR_SP_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[SP + imm8*4]",
        check: prop_ldr_sp_result,
    },
    Property {
        name: "SP unchanged",
        check: prop_ldr_sp_sp_unchanged,
    },
    Property {
        name: "NZCV unchanged",
        check: prop_ldr_sp_flags_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_ldr_sp_pc_advance,
    },
];

/// RP2040 Thumb-16 `LDR Rt, [SP, #imm8]` (T2) specification.
///
/// SP-relative 32-bit load. Setup overrides SP to a safe base
/// inside the RAM window and pre-writes the expected value at
/// `SP + imm8*4`. SP is verified unchanged post-execute.
pub const LDR_SP_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, SP+imm8)",
    encoding: LDR_SP_IMM8_ENCODING,
    operands: LDR_PC_SP_OPERANDS,
    setup: setup_ldr_sp_imm8,
    execute: execute_thumb16,
    properties: LDR_SP_IMM8_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 15 — STR Rt, [Rn, #imm5] (T1, first store spec)
// ---------------------------------------------------------------------------
//
// Encoding: `01100 imm5[5] Rn[3] Rt[3]` → base 0x6000 (decode.rs
// line 474, `is_load = false`). Effective address: `Rn + imm5*4`.
// Operation: `memory[Rn + imm5*4] = Rt`. No registers or flags
// modified. PC += 2.
//
// # First store spec — bus-observing properties
//
// Loads (LDR) surface their result in `Rt`, testable with the
// existing state-only `PropertyCheckFn<S>`. Stores write to memory,
// invisible to `fn(&S, &S, &[u64])`. Step 15 introduces
// [`BusProperty<S>`] (sidecar to `InstructionSpec`, checked by
// `testkit::properties::run_with_bus`) whose check function receives
// the post-execute `&MockBus` and can `peek_u32` the stored value.
// The sidecar approach avoids touching all existing specs.
//
// # Aliasing (Rt == Rn)
//
// STR reads both Rt and Rn *before* writing memory. When Rt == Rn,
// the stored value equals the base register value (= `rn_base`, not
// `init_Rt`). Setup writes Rn LAST so the shared register holds
// `rn_base` under aliasing, and the bus property expects `pre.r[rt]`
// (= `rn_base` after last-write-wins) as the stored value.

/// Byte offset from `pc` for the Rn anchor (same as LDR_IMM5).
const STR_IMM5_RN_BASE_OFFSET: u32 = 0x1000;

// Operand slice indices for STR_IMM5 (`[Rt, Rn, imm5, init_Rt]`).
const STR_IMM5_OP_RT: usize = 0;
const STR_IMM5_OP_RN: usize = 1;
const STR_IMM5_OP_IMM5: usize = 2;
const STR_IMM5_OP_INIT_RT: usize = 3;

/// Setup for STR Rt, [Rn, #imm5]: seed `Rt` with `init_Rt` and
/// anchor `Rn` at `pc + STR_IMM5_RN_BASE_OFFSET`. **Rn is written
/// last** so that when `Rt == Rn`, the register holds `rn_base`
/// (= the address base), ensuring the effective address is safe.
fn setup_str_imm5(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[STR_IMM5_OP_RT] as usize;
    let rn = ops[STR_IMM5_OP_RN] as usize;
    let imm5 = ops[STR_IMM5_OP_IMM5] as u32;
    let init_rt = ops[STR_IMM5_OP_INIT_RT] as u32;

    // Write Rt first, then Rn. If Rt == Rn, Rn's write wins.
    state.reg.r[rt] = init_rt;

    let rn_base = state.reg.pc.wrapping_add(STR_IMM5_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;

    let effective_addr = rn_base.wrapping_add(imm5 * 4);
    debug_assert!(
        (effective_addr - state.reg.pc) < 0x1080,
        "setup_str_imm5: effective_addr outside expected RAM region"
    );
    debug_assert_eq!(
        effective_addr % 4,
        0,
        "setup_str_imm5: effective_addr must be word-aligned"
    );
}

fn prop_str_imm5_rt_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[STR_IMM5_OP_RT] as usize;
    if post.reg.r[rt] == pre.reg.r[rt] {
        Ok(())
    } else {
        Err(PropFailure::new("STR imm5 must not modify Rt"))
    }
}

fn prop_str_imm5_rn_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[STR_IMM5_OP_RN] as usize;
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new("STR imm5 must not modify Rn"))
    }
}

fn prop_str_imm5_flags_unchanged(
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
        Err(PropFailure::new("STR imm5 must not touch any APSR flag"))
    }
}

fn prop_str_imm5_pc_advance(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("STR imm5 PC did not advance by 2"))
    }
}

/// **Bus-observing property**: memory at `Rn + imm5*4` must contain
/// the value that was in `Rt` at execute time.
///
/// When `Rt == Rn`, setup wrote `rn_base` to the shared register
/// (Rn was written last), so the stored value is `rn_base`
/// (not `init_Rt`). The property reads `pre.r[rt]` (the post-setup
/// snapshot, which reflects the last-write-wins result) so the
/// aliasing case is handled uniformly.
fn prop_str_imm5_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[STR_IMM5_OP_RT] as usize;
    let rn = ops[STR_IMM5_OP_RN] as usize;
    let imm5 = ops[STR_IMM5_OP_IMM5] as u32;

    let rn_base = pre.reg.r[rn];
    let effective_addr = rn_base.wrapping_add(imm5 * 4);
    let expected_stored = pre.reg.r[rt];

    let actual = post_bus.peek_u32(effective_addr);
    if actual == expected_stored {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR imm5 memory[Rn + imm5*4] != Rt (store mismatch)",
        ))
    }
}

const STR_IMM5_ENCODING: Encoding = Encoding {
    base: 0x0000_6000,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rt",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
        OperandField {
            name: "imm5",
            bits: &[BitRange { lsb: 6, width: 5 }],
        },
    ],
};

const STR_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STR_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: prop_str_imm5_rt_unchanged,
    },
    Property {
        name: "Rn unchanged",
        check: prop_str_imm5_rn_unchanged,
    },
    Property {
        name: "NZCV unchanged",
        check: prop_str_imm5_flags_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_str_imm5_pc_advance,
    },
];

/// Bus-observing properties for STR_IMM5, passed to `run_with_bus`.
pub const STR_IMM5_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + imm5*4] == Rt",
    check: prop_str_imm5_mem_written,
}];

/// RP2040 Thumb-16 `STR Rt, [Rn, #imm5]` (T1) specification.
///
/// First store spec. State properties (registers, flags, PC) are in
/// `STR_IMM5.properties`; the memory write verification is in
/// [`STR_IMM5_BUS_PROPERTIES`] (sidecar, passed to
/// [`run_with_bus`]).
pub const STR_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR (Thumb-16, imm5)",
    encoding: STR_IMM5_ENCODING,
    operands: STR_IMM5_OPERANDS,
    setup: setup_str_imm5,
    execute: execute_thumb16,
    properties: STR_IMM5_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 16 — LDRB/STRB/LDRH/STRH Rt, [Rn, #imm5]
// ---------------------------------------------------------------------------
//
// Byte and halfword immediate-offset load/store variants. All four
// share the same encoding field layout as LDR/STR imm5
// (`Rt[2:0] Rn[5:3] imm5[10:6]`) but differ in:
//
// | Mnemonic | Base   | Scaling | Width  |
// |----------|--------|---------|--------|
// | STRB     | 0x7000 | ×1     | 1 byte |
// | LDRB     | 0x7800 | ×1     | 1 byte |
// | STRH     | 0x8000 | ×2     | 2 bytes|
// | LDRH     | 0x8800 | ×2     | 2 bytes|
//
// Loads zero-extend to 32 bits. Stores truncate Rt to the access
// width. No flags touched. PC += 2. Rn unchanged (except LDRB/LDRH
// when Rt == Rn — UNPREDICTABLE, handled with early-return).

/// Shared encoding field layout for all byte/halfword imm5 variants.
/// Same positions as word-form LDR/STR but with different bases.
const LDST_BH_IMM5_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
    OperandField {
        name: "imm5",
        bits: &[BitRange { lsb: 6, width: 5 }],
    },
];

/// Operand indices (shared by all 4 variants).
const BH_OP_RT: usize = 0;
const BH_OP_RN: usize = 1;
const BH_OP_IMM5: usize = 2;
const BH_OP_ENV: usize = 3; // init_mem_value (loads) or init_Rt (stores)

/// Rn base offset from `pc` (same as LDR/STR imm5).
const BH_RN_BASE_OFFSET: u32 = 0x1000;

// --- Shared property helpers (reused across all 4 variants) ---

fn prop_bh_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "Rn must not change (load/store byte/half)",
        ))
    }
}

fn prop_bh_flags_unchanged(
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
        Err(PropFailure::new(
            "NZCV must not change (load/store byte/half)",
        ))
    }
}

fn prop_bh_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "PC must advance by 2 (load/store byte/half)",
        ))
    }
}

// ===================== LDRB Rt, [Rn, #imm5] (T1) =====================
//
// Encoding: `01111 imm5[5] Rn[3] Rt[3]` → base 0x7800.
// Address: `Rn + imm5` (byte offset, no scaling).
// Result: `Rt = zero_extend(memory_byte)`.

fn setup_ldrb_imm5(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[BH_OP_RN] as usize;
    let imm5 = ops[BH_OP_IMM5] as u32;
    let init_mem = ops[BH_OP_ENV] as u8;
    let rn_base = state.reg.pc.wrapping_add(BH_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm5);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrb_imm5: MockBus write8 must succeed");
}

fn prop_ldrb_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let init_mem = ops[BH_OP_ENV] as u32; // zero-extended u8 → u32
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDRB Rt != zero_extend(memory_byte)"))
    }
}

const LDRB_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const LDRB_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(byte)",
        check: prop_ldrb_result,
    },
    Property {
        name: "Rn unchanged (unless Rt==Rn)",
        check: prop_bh_rn_unchanged_unless_aliased,
    },
    Property {
        name: "NZCV unchanged",
        check: prop_bh_flags_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_bh_pc_advance,
    },
];

pub const LDRB_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB (Thumb-16, imm5)",
    encoding: Encoding {
        base: 0x0000_7800,
        width: 2,
        operand_fields: LDST_BH_IMM5_FIELDS,
    },
    operands: LDRB_IMM5_OPERANDS,
    setup: setup_ldrb_imm5,
    execute: execute_thumb16,
    properties: LDRB_IMM5_PROPERTIES,
};

// ===================== STRB Rt, [Rn, #imm5] (T1) =====================
//
// Encoding: `01110 imm5[5] Rn[3] Rt[3]` → base 0x7000.
// Address: `Rn + imm5` (byte offset, no scaling).
// Stores low byte of Rt: `memory_byte[addr] = Rt & 0xFF`.

fn setup_strb_imm5(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    let init_rt = ops[BH_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(BH_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base; // Rn last (aliasing safety)
}

fn prop_strb_rt_unchanged(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    if post.reg.r[rt] == pre.reg.r[rt] {
        Ok(())
    } else {
        Err(PropFailure::new("STRB must not modify Rt"))
    }
}

fn prop_strb_rn_unchanged(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[BH_OP_RN] as usize;
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new("STRB must not modify Rn"))
    }
}

fn prop_strb_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    let imm5 = ops[BH_OP_IMM5] as u32;
    let rn_base = pre.reg.r[rn];
    let addr = rn_base.wrapping_add(imm5);
    let expected = (pre.reg.r[rt] & 0xFF) as u8;
    let actual = post_bus.peek_u8(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRB memory_byte != Rt & 0xFF"))
    }
}

const STRB_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STRB_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: prop_strb_rt_unchanged,
    },
    Property {
        name: "Rn unchanged",
        check: prop_strb_rn_unchanged,
    },
    Property {
        name: "NZCV unchanged",
        check: prop_bh_flags_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_bh_pc_advance,
    },
];

pub const STRB_IMM5_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte == Rt & 0xFF",
    check: prop_strb_mem_written,
}];

pub const STRB_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB (Thumb-16, imm5)",
    encoding: Encoding {
        base: 0x0000_7000,
        width: 2,
        operand_fields: LDST_BH_IMM5_FIELDS,
    },
    operands: STRB_IMM5_OPERANDS,
    setup: setup_strb_imm5,
    execute: execute_thumb16,
    properties: STRB_IMM5_PROPERTIES,
};

// ===================== LDRH Rt, [Rn, #imm5] (T1) =====================
//
// Encoding: `10001 imm5[5] Rn[3] Rt[3]` → base 0x8800.
// Address: `Rn + imm5*2` (halfword scaling).
// Result: `Rt = zero_extend(memory_halfword)`.

fn setup_ldrh_imm5(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[BH_OP_RN] as usize;
    let imm5 = ops[BH_OP_IMM5] as u32;
    let init_mem = ops[BH_OP_ENV] as u16;
    let rn_base = state.reg.pc.wrapping_add(BH_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm5 * 2);
    bus.write16(&(), addr, init_mem)
        .expect("setup_ldrh_imm5: MockBus write16 must succeed");
}

fn prop_ldrh_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let init_mem = ops[BH_OP_ENV] as u32; // zero-extended u16 → u32
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDRH Rt != zero_extend(memory_halfword)"))
    }
}

const LDRH_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate { min: 0, max: 65535 },
    },
];

const LDRH_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(halfword)",
        check: prop_ldrh_result,
    },
    Property {
        name: "Rn unchanged (unless Rt==Rn)",
        check: prop_bh_rn_unchanged_unless_aliased,
    },
    Property {
        name: "NZCV unchanged",
        check: prop_bh_flags_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_bh_pc_advance,
    },
];

pub const LDRH_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH (Thumb-16, imm5)",
    encoding: Encoding {
        base: 0x0000_8800,
        width: 2,
        operand_fields: LDST_BH_IMM5_FIELDS,
    },
    operands: LDRH_IMM5_OPERANDS,
    setup: setup_ldrh_imm5,
    execute: execute_thumb16,
    properties: LDRH_IMM5_PROPERTIES,
};

// ===================== STRH Rt, [Rn, #imm5] (T1) =====================
//
// Encoding: `10000 imm5[5] Rn[3] Rt[3]` → base 0x8000.
// Address: `Rn + imm5*2` (halfword scaling).
// Stores low halfword of Rt: `memory_half[addr] = Rt & 0xFFFF`.

fn setup_strh_imm5(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    let init_rt = ops[BH_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(BH_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base; // Rn last (aliasing safety)
}

fn prop_strh_rt_unchanged(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    if post.reg.r[rt] == pre.reg.r[rt] {
        Ok(())
    } else {
        Err(PropFailure::new("STRH must not modify Rt"))
    }
}

fn prop_strh_rn_unchanged(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[BH_OP_RN] as usize;
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new("STRH must not modify Rn"))
    }
}

fn prop_strh_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    let imm5 = ops[BH_OP_IMM5] as u32;
    let rn_base = pre.reg.r[rn];
    let addr = rn_base.wrapping_add(imm5 * 2);
    let expected = (pre.reg.r[rt] & 0xFFFF) as u16;
    let actual = post_bus.peek_u16(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRH memory_half != Rt & 0xFFFF"))
    }
}

const STRH_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STRH_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: prop_strh_rt_unchanged,
    },
    Property {
        name: "Rn unchanged",
        check: prop_strh_rn_unchanged,
    },
    Property {
        name: "NZCV unchanged",
        check: prop_bh_flags_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_bh_pc_advance,
    },
];

pub const STRH_IMM5_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_half == Rt & 0xFFFF",
    check: prop_strh_mem_written,
}];

pub const STRH_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH (Thumb-16, imm5)",
    encoding: Encoding {
        base: 0x0000_8000,
        width: 2,
        operand_fields: LDST_BH_IMM5_FIELDS,
    },
    operands: STRH_IMM5_OPERANDS,
    setup: setup_strh_imm5,
    execute: execute_thumb16,
    properties: STRH_IMM5_PROPERTIES,
};
