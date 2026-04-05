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

use essiun_core::bus::MockBus;
use essiun_core::isa_spec::{
    BitRange, Encoding, InstructionSpec, OperandDef, OperandField, OperandKind, PropFailure,
    Property,
    bv::{add_with_carry_u32, nz_u32},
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
