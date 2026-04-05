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

use essiun_core::bus::MockBus;
use essiun_core::isa_spec::{
    BitRange, Encoding, InstructionSpec, OperandDef, OperandField, OperandKind, PropFailure,
    Property,
};

use crate::cpu::execute::execute_one;
use crate::cpu::state::CpuState;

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

fn prop_pc_advance(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if post.reg.pc == pre.reg.pc.wrapping_add(2) {
        Ok(())
    } else {
        Err(PropFailure::new("UXTB PC did not advance by 2"))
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
        check: prop_result,
    },
    Property {
        name: "APSR flags unchanged",
        check: prop_flags_unchanged,
    },
    Property {
        name: "PC advances by 2",
        check: prop_pc_advance,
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
