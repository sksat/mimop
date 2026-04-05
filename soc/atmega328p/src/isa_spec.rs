//! Phase S-0 hand-coded sample: ATmega328P AVR `ADD Rd, Rr` spec.
//!
//! This file is a Phase S-0 deliverable (DESIGN.md §13.7 / §17 B).
//! AVR ADD is the *critical* sample: it stress-tests whether the
//! `InstructionSpec<S>` IR can express an ISA whose execute contract is
//! fundamentally different from Cortex-M (see DESIGN.md §13.7
//! "Bus 抽象化と execute 規約差" for the full diff).
//!
//! # What this spec proves
//!
//! 1. **Split encoded operand**: AVR ADD's second register `r` lives in
//!    bit 9 and bits `[3:0]`, non-contiguous. The IR's `OperandField.bits:
//!    &[BitRange]` representation expresses this directly.
//! 2. **Caller-side fetch+decode+PC-advance**: AVR's `execute()` expects
//!    the caller to have already fetched the instruction word, decoded
//!    it, and advanced `cpu.pc`. The Layer 1 IR's `ExecuteFn<S>` can
//!    wrap that entire sequence by choosing `S = AvrTestState` —
//!    a SoC-local wrapper containing `AvrCpuState` + a fixed-size flash
//!    buffer. The real `execute()` hot path is not modified.
//! 3. **Flag-rich properties**: ADD updates H/C/N/Z/V/S (6 flags). The IR
//!    handles arbitrarily many `Property<S>` entries.
//!
//! # What this spec does NOT cover (deferred to S-1 or later)
//!
//! - The bus / flash sync dance (`reg_shadow`, `clear_dirty`, `reg_dirty`)
//!   that `Atmega328pSystem::step_one` performs around `execute()`. For
//!   ADD this is a no-op because ADD touches neither I/O nor flash, so
//!   the simplified adapter below is correct.
//! - Multi-word instructions. ADD is 1 word (16 bits).
//! - Skip semantics. ADD never sets `skip_next`.

use essiun_core::bus::MockBus;
use essiun_core::isa_spec::{
    BitRange, Encoding, InstructionSpec, OperandDef, OperandField, OperandKind, PropFailure,
    Property,
    bv::{add_with_carry_u8, half_carry_add_u8, nz_u8},
};

use crate::bus::{Atmega328pBus, AvrBusCtx};
use crate::cpu::decode::{Decoded, decode};
use crate::cpu::execute::execute;
use crate::cpu::state::{AvrCpuState, SREG_C, SREG_H, SREG_N, SREG_S, SREG_V, SREG_Z};

// ---------------------------------------------------------------------------
// AvrTestState: SoC-chosen `S` that wraps CpuState + flash + bus
// ---------------------------------------------------------------------------

/// AVR-side Layer 1 state: pairs [`AvrCpuState`] with a fixed-size flash
/// buffer.
///
/// This is the `S` type parameter for AVR's [`InstructionSpec<S>`]. It
/// exists because AVR's `execute()` takes `flash: &[u8]`, which doesn't
/// fit into the simple `(state, mock_bus)` shape used by RP2040/RP2350.
/// Wrapping the flash inside `S` keeps the hot path `execute()` untouched
/// and leaves the IR ISA-neutral.
///
/// The flash is deliberately small (16 bytes = 8 AVR instruction words,
/// enough for any 1-2 word instruction plus padding). No heap allocation.
///
/// The AVR data bus ([`Atmega328pBus`]) is constructed fresh inside the
/// execute adapter because it does not implement `Debug` / `Clone` and we
/// do not want to touch the hot-path type to derive them. The runner
/// overhead is paid only during Layer 1 test runs.
#[derive(Debug, Clone)]
pub struct AvrTestState {
    pub cpu: AvrCpuState,
    pub flash: [u8; 16],
}

impl AvrTestState {
    pub fn new() -> Self {
        Self {
            cpu: AvrCpuState::new(),
            flash: [0u8; 16],
        }
    }
}

impl Default for AvrTestState {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Setup / execute adapters
// ---------------------------------------------------------------------------

/// `operands` layout for AVR ADD:
/// - `[0]` d: destination register index (5 bits, 0..32)
/// - `[1]` r: source register index (5 bits, 0..32)
/// - `[2]` init_Rd: initial value of Rd (u8)
/// - `[3]` init_Rr: initial value of Rr (u8; ignored if d == r)
///
/// **TODO(S-1)**: The encoding assembly (`0x0C00 | (r[4] << 9) | ...`)
/// duplicates information already present in [`AVR_ADD_ENCODING`]'s
/// `operand_fields`. The S-1 runner will take over instruction word
/// assembly using the `BitRange` slices directly, and this setup will
/// be simplified to only write the environment operands (init_Rd /
/// init_Rr) into `state.cpu.r[]`. A drift test that re-encodes via
/// both paths and asserts equality will be part of S-1's first commit.
fn setup_avr_add(state: &mut AvrTestState, _mock_bus: &mut MockBus, operands: &[u64]) {
    let d = operands[0] as u8;
    let r = operands[1] as u8;
    let init_rd = operands[2] as u8;
    let init_rr = operands[3] as u8;

    // Encode ADD Rd, Rr: 0000 11rd dddd rrrr
    // bits [15:10] = 000011
    // bit 9        = r[4]
    // bits [8:4]   = d[4:0]
    // bits [3:0]   = r[3:0]
    let word: u16 = 0x0C00
        | ((r as u16 & 0x10) << 5)     // r[4] → bit 9
        | ((d as u16 & 0x1F) << 4)     // d[4:0] → bits [8:4]
        | (r as u16 & 0x0F); // r[3:0] → bits [3:0]

    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.r[d as usize] = init_rd;
    if d != r {
        state.cpu.r[r as usize] = init_rr;
    }
}

/// Run AVR's `execute()` after fetching + decoding + advancing PC.
///
/// This is the SoC-side adapter that hides the caller-side contract
/// (fetch, decode, `cpu.pc += words`) behind the IR's uniform
/// `ExecuteFn<S>` shape. The `mock_bus` parameter is unused because AVR
/// ADD does not touch the data bus; real AVR instructions that do touch
/// the bus will use `state.bus: Atmega328pBus` instead.
fn execute_avr_add(state: &mut AvrTestState, _mock_bus: &mut MockBus) {
    let pc = state.cpu.pc as usize;
    let word1 = u16::from_le_bytes([state.flash[pc * 2], state.flash[pc * 2 + 1]]);
    let word2 = if pc * 2 + 3 < state.flash.len() {
        u16::from_le_bytes([state.flash[pc * 2 + 2], state.flash[pc * 2 + 3]])
    } else {
        0
    };

    let Decoded { insn, words } = decode(word1, word2);

    // AVR contract: advance PC before execute
    state.cpu.pc += words as u32;

    // Construct a fresh AVR data bus for this execution (see AvrTestState
    // docs for rationale — keeps Atmega328pBus free of Debug/Clone).
    let mut avr_bus = Atmega328pBus::new();
    avr_bus.reg_shadow = state.cpu.r;
    avr_bus.clear_dirty();

    execute(&mut state.cpu, &mut avr_bus, &AvrBusCtx, &state.flash, insn)
        .expect("execute should succeed on well-formed ADD");

    // Write back any bus-touched registers (ADD doesn't touch, but keep
    // the adapter contract honest for future instructions).
    for i in 0..32 {
        if avr_bus.reg_dirty[i] {
            state.cpu.r[i] = avr_bus.reg_shadow[i];
        }
    }
}

// ---------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------

fn prop_result(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let expected = pre.cpu.r[d].wrapping_add(pre.cpu.r[r]);
    if post.cpu.r[d] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADD result mismatch"))
    }
}

fn prop_flag_z(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (result, _, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], false);
    let (_, z) = nz_u8(result);
    if post.cpu.flag(SREG_Z) == z {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADD Z flag mismatch"))
    }
}

fn prop_flag_n(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (result, _, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], false);
    let (n, _) = nz_u8(result);
    if post.cpu.flag(SREG_N) == n {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADD N flag mismatch"))
    }
}

fn prop_flag_c(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (_, carry, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], false);
    if post.cpu.flag(SREG_C) == carry {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADD C flag mismatch"))
    }
}

fn prop_flag_v(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (_, _, overflow) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], false);
    if post.cpu.flag(SREG_V) == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADD V flag mismatch"))
    }
}

fn prop_flag_h(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let rd = pre.cpu.r[d];
    let rr = pre.cpu.r[r];
    let (result, _, _) = add_with_carry_u8(rd, rr, false);
    let expected_h = half_carry_add_u8(rd, rr, result);
    if post.cpu.flag(SREG_H) == expected_h {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADD H flag mismatch"))
    }
}

/// S flag **consistency** check: verifies that `post.S == post.N XOR post.V`
/// as required by AVR ISA (S is always defined as N⊕V for every
/// flag-updating instruction).
///
/// **Note**: this property is a post-state consistency check, not a
/// forall reference comparison. If the emulator miscalculates both N
/// and V symmetrically, this check will not catch the error. The
/// per-flag `prop_flag_n` / `prop_flag_v` (which *do* compare against
/// the `bv::add_with_carry_u8` reference) catch that case. Together
/// they ensure both individual flag correctness and S consistency.
fn prop_flag_s(_pre: &AvrTestState, post: &AvrTestState, _ops: &[u64]) -> Result<(), PropFailure> {
    let expected_s = post.cpu.flag(SREG_N) ^ post.cpu.flag(SREG_V);
    if post.cpu.flag(SREG_S) == expected_s {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADD S flag mismatch (S != N XOR V)"))
    }
}

fn prop_pc_advance(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.cpu.pc == pre.cpu.pc.wrapping_add(1) {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADD PC did not advance by 1 word"))
    }
}

// ---------------------------------------------------------------------------
// The spec
// ---------------------------------------------------------------------------

const AVR_ADD_ENCODING: Encoding = Encoding {
    // ADD Rd, Rr: 0000 11rd dddd rrrr → 0x0C00 base
    base: 0x0000_0C00,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "d",
            // d[4:0] → bits [8:4] (contiguous)
            bits: &[BitRange { lsb: 4, width: 5 }],
        },
        OperandField {
            name: "r",
            // r[4] → bit 9, r[3:0] → bits [3:0] (split, MSB-first)
            bits: &[BitRange { lsb: 9, width: 1 }, BitRange { lsb: 0, width: 4 }],
        },
    ],
};

const AVR_ADD_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d",
        kind: OperandKind::Register { max: 31 },
    },
    OperandDef {
        name: "r",
        kind: OperandKind::Register { max: 31 },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rr",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

const AVR_ADD_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd + Rr (mod 256)",
        check: prop_result,
    },
    Property {
        name: "Z flag",
        check: prop_flag_z,
    },
    Property {
        name: "N flag",
        check: prop_flag_n,
    },
    Property {
        name: "C flag",
        check: prop_flag_c,
    },
    Property {
        name: "V flag",
        check: prop_flag_v,
    },
    Property {
        name: "H flag (half carry)",
        check: prop_flag_h,
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: prop_flag_s,
    },
    Property {
        name: "PC advances by 1 word",
        check: prop_pc_advance,
    },
];

/// ATmega328P `ADD Rd, Rr` specification.
pub const AVR_ADD: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR ADD (Rd, Rr)",
    encoding: AVR_ADD_ENCODING,
    operands: AVR_ADD_OPERANDS,
    setup: setup_avr_add,
    execute: execute_avr_add,
    properties: AVR_ADD_PROPERTIES,
};
