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
// Setup / execute adapters
// ---------------------------------------------------------------------------

/// Write the initial Rn and Rm register values into `state`.
///
/// `operands` layout (see [`ADDS_REG3`]):
/// - `[0]` Rd (encoded, 3 bits)
/// - `[1]` Rn (encoded, 3 bits)
/// - `[2]` Rm (encoded, 3 bits)
/// - `[3]` initial Rn value (env, u32)
/// - `[4]` initial Rm value (env, u32)
///
/// # Runner contract (enforced by the S-1 runner, not by this spec)
///
/// Before calling this `setup`, the runner has already:
/// 1. Set `state.reg.pc` to the RAM base address of the MockBus
///    (conventionally `0x2000_0000` for RP2040 fixtures).
/// 2. Set `state.reg.sp_main` to a valid stack pointer
///    (conventionally `0x2004_0000`).
/// 3. Built the 16-bit encoded instruction word from `encoding` +
///    `operands[0..3]` (Rd/Rn/Rm) and `bus.load(state.reg.pc,
///    &word.to_le_bytes())`-ed it.
/// 4. Reset any SoC-specific exception state (e.g., IT block for
///    RP2350 — see DESIGN.md §13.7 Exclusion K).
///
/// `setup` only initializes the environment operands (`operands[3..]`)
/// into register file fields. No bus access, no pc/sp touch.
fn setup_adds_reg3(state: &mut CpuState, _bus: &mut MockBus, operands: &[u64]) {
    let rn = operands[1] as usize;
    let rm = operands[2] as usize;
    let a = operands[3] as u32;
    let b = operands[4] as u32;
    state.reg.r[rn] = a;
    state.reg.r[rm] = b;
}

/// Run the real RP2040 execute_one with a MockBus and unit context.
///
/// **Hot path is unchanged**: this just calls the existing function.
/// The type signature `(state, bus, &())` relies on MockBus's
/// `impl<Ctx> BusAccessor<Ctx> for MockBus` blanket implementation so
/// the bus context is free.
fn execute_adds_reg3(state: &mut CpuState, bus: &mut MockBus) {
    execute_one(state, bus, &()).expect("execute_one should succeed on well-formed ADDS");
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
    execute: execute_adds_reg3,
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

fn setup_subs_reg3(state: &mut CpuState, _bus: &mut MockBus, operands: &[u64]) {
    let rn = operands[1] as usize;
    let rm = operands[2] as usize;
    let init_rn = operands[3] as u32;
    let init_rm = operands[4] as u32;
    state.reg.r[rn] = init_rn;
    // Handle the rn == rm aliasing case: when both operand indices
    // refer to the same register, the second write wins and the runner
    // observes `Rn == Rm == init_rm` in pre-state. The properties then
    // see `expected = init_rm - init_rm = 0`, which is also what the
    // impl computes (both register reads return init_rm). The outcome
    // is therefore well-defined under any aliasing pattern.
    state.reg.r[rm] = init_rm;
}

fn execute_subs_reg3(state: &mut CpuState, bus: &mut MockBus) {
    execute_one(state, bus, &()).expect("execute_one should succeed on well-formed SUBS");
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
    execute: execute_subs_reg3,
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

fn setup_ands(state: &mut CpuState, _bus: &mut MockBus, operands: &[u64]) {
    let rdn = operands[0] as usize;
    let rm = operands[1] as usize;
    let init_rdn = operands[2] as u32;
    let init_rm = operands[3] as u32;
    state.reg.r[rdn] = init_rdn;
    state.reg.r[rm] = init_rm;
}

fn execute_ands(state: &mut CpuState, bus: &mut MockBus) {
    execute_one(state, bus, &()).expect("execute_one should succeed on well-formed ANDS");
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
    execute: execute_ands,
    properties: ANDS_PROPERTIES,
};
