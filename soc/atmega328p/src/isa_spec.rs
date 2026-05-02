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
    Property, PropertyCheck,
    bv::{add_with_carry_u8, half_borrow_sub_u8, half_carry_add_u8, nz_u8, sub_with_borrow_u8},
};

use crate::bus::{Atmega328pBus, AvrBusCtx};
use crate::cpu::decode::{Decoded, decode};
use crate::cpu::execute::execute;
use crate::cpu::state::{
    AvrCpuState, SREG_C, SREG_H, SREG_I, SREG_N, SREG_S, SREG_T, SREG_V, SREG_Z,
};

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
// CpuSnapshot impl for PropertyCheck evaluation (runner-only)
// ---------------------------------------------------------------------------

impl essiun_core::isa_spec::CpuSnapshot for AvrTestState {
    fn pc_byte_addr(&self) -> u64 {
        self.cpu.pc as u64 * 2
    }

    fn gpr(&self, index: usize) -> Option<u64> {
        if index < 32 {
            Some(self.cpu.r[index] as u64)
        } else {
            None
        }
    }

    fn flag(&self, id: u8) -> Option<bool> {
        if id < 8 {
            Some(self.cpu.flag(id))
        } else {
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Shared setup / execute helpers for the `<opcode> Rd, Rr` family
// ---------------------------------------------------------------------------
//
// AVR ADD / SUB / AND / OR / EOR / MOV / CP / ... all share the same
// instruction layout: `<base> | r[4]<<9 | d[4:0]<<4 | r[3:0]`. The only
// difference across specs is the base word. The two helpers below
// factor the common setup (encoding assembly + register file init) and
// execute (fetch + decode + PC advance + execute + register writeback)
// so each per-spec adapter shrinks to a 3-line wrapper.
//
// Per-spec setup wrappers are still required because `SetupFn<S>` is a
// 3-argument fn pointer and Rust's stable language does not let us bake
// a `const BASE: u16` into a fn pointer. Each wrapper passes its base
// to [`avr_setup_rd_rr`].
//
// Execute, on the other hand, takes no spec-specific parameters, so all
// specs share a single [`avr_execute_rd_rr`] fn pointer.
//
// `operands` layout (matches every `<opcode> Rd, Rr` spec):
//   `[0]` d: destination register index (5 bits, 0..32)
//   `[1]` r: source register index (5 bits, 0..32)
//   `[2]` init_Rd: initial value of Rd (u8)
//   `[3]` init_Rr: initial value of Rr (u8; ignored if d == r)

/// Common setup for every AVR two-register instruction: assemble the
/// encoded word from `(base, d, r)`, drop it into `state.flash[0..2]`,
/// reset the PC to 0, and seed `r[d]` / `r[r]` with the environment
/// operands. Callers are per-spec wrappers that pass their base word.
///
/// Aliasing case (`d == r`): the second register write is skipped so
/// `r[d]` stays at `init_rd`. Properties then observe
/// `expected = op(init_rd, init_rd)` and the impl computes the same;
/// both give identical observable state regardless of opcode. RP2040's
/// `setup_reg3` uses an equivalent "unconditional last-write-wins"
/// idiom — the two ISAs differ in style but converge on identical
/// post-setup state.
fn avr_setup_rd_rr(state: &mut AvrTestState, ops: &[u64], base: u16) {
    let d = ops[0] as u8;
    let r = ops[1] as u8;
    let init_rd = ops[2] as u8;
    let init_rr = ops[3] as u8;

    // Encode `<base> | r[4]<<9 | d[4:0]<<4 | r[3:0]`.
    let word: u16 = base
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

/// Common execute for every AVR two-register instruction: fetch +
/// decode the word at `state.cpu.pc`, advance PC per AVR's caller-side
/// contract, build a fresh [`Atmega328pBus`] mirror of `state.cpu.r`,
/// call the real [`crate::cpu::execute::execute`], then write back any
/// bus-dirty registers into `state.cpu.r[]`.
///
/// Safe to share across specs because none of the currently-covered
/// ADD/SUB/AND/OR/EOR/MOV/CP/... family touches the data bus in a way
/// that differs per opcode: they all decode via the same `decode()`
/// dispatch and the bus write-back path is opcode-agnostic. A future
/// spec that needs specialized post-execute handling (e.g., LPM which
/// reads from flash) would introduce its own execute adapter.
fn avr_execute_rd_rr(state: &mut AvrTestState, _mock_bus: &mut MockBus) {
    let pc = state.cpu.pc as usize;
    let word1 = u16::from_le_bytes([state.flash[pc * 2], state.flash[pc * 2 + 1]]);
    let word2 = if pc * 2 + 3 < state.flash.len() {
        u16::from_le_bytes([state.flash[pc * 2 + 2], state.flash[pc * 2 + 3]])
    } else {
        0
    };

    let Decoded { insn, words } = decode(word1, word2);

    // AVR contract: advance PC before execute.
    state.cpu.pc += words as u32;

    // Construct a fresh AVR data bus (see AvrTestState docs for why we
    // don't keep it in the state type).
    let mut avr_bus = Atmega328pBus::new();
    avr_bus.reg_shadow = state.cpu.r;
    avr_bus.clear_dirty();

    execute(&mut state.cpu, &mut avr_bus, &AvrBusCtx, &state.flash, insn)
        .expect("execute should succeed on well-formed AVR Rd,Rr instruction");

    // Write back bus-touched registers. ADD/SUB/AND don't use this path
    // but the contract is kept honest for specs that will.
    for i in 0..32 {
        if avr_bus.reg_dirty[i] {
            state.cpu.r[i] = avr_bus.reg_shadow[i];
        }
    }
}

// ---------------------------------------------------------------------------
// Per-spec setup wrappers (thin; each one bakes in the opcode's base)
// ---------------------------------------------------------------------------

/// Setup wrapper for AVR `ADD Rd, Rr`.
fn setup_avr_add(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr(state, ops, 0x0C00);
}

// ---------------------------------------------------------------------------
// Properties
// ---------------------------------------------------------------------------

/// S flag **consistency** check: verifies that `post.S == post.N XOR post.V`
/// as required by AVR ISA (S is always defined as N⊕V for every
/// flag-updating instruction).
///
/// **Note**: this property is a post-state consistency check, not a
/// forall reference comparison. If the emulator miscalculates both N
/// and V symmetrically, this check will not catch the error. The
/// per-flag N / V properties (which *do* compare against the
/// `bv::add_with_carry_u8` reference) catch that case. Together they
/// ensure both individual flag correctness and S consistency.
fn prop_add_flag_s(
    _pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected_s = post.cpu.flag(SREG_N) ^ post.cpu.flag(SREG_V);
    if post.cpu.flag(SREG_S) == expected_s {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADD S flag mismatch (S != N XOR V)"))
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
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                pre.cpu.r[d].wrapping_add(pre.cpu.r[r]) as u64
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (result, _, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                let (_, z) = nz_u8(result);
                z
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (result, _, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                let (n, _) = nz_u8(result);
                n
            },
        },
    },
    Property {
        name: "C flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (_, carry, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                carry
            },
        },
    },
    Property {
        name: "V flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (_, _, overflow) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                overflow
            },
        },
    },
    Property {
        name: "H flag (half carry)",
        check: PropertyCheck::FlagEq {
            flag: SREG_H,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let rd = pre.cpu.r[d];
                let rr = pre.cpu.r[r];
                let (result, _, _) = add_with_carry_u8(rd, rr, false);
                half_carry_add_u8(rd, rr, result)
            },
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_add_flag_s),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// ATmega328P `ADD Rd, Rr` specification.
pub const AVR_ADD: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR ADD (Rd, Rr)",
    encoding: AVR_ADD_ENCODING,
    operands: AVR_ADD_OPERANDS,
    setup: setup_avr_add,
    execute: avr_execute_rd_rr,
    properties: AVR_ADD_PROPERTIES,
};

// ---------------------------------------------------------------------------
// AVR `SUB Rd, Rr` — Phase S-2 Step 3 arithmetic sibling of ADD
// ---------------------------------------------------------------------------
//
// Encoding: `0001 10rd dddd rrrr` → 0x1800 base. Same split-field for `r`
// as ADD (`r[4]` at bit 9, `r[3:0]` at bits [3:0]).
//
// Per ATmega328P datasheet §6.4.101:
//   Rd ← Rd - Rr
//   H = !Rd3·Rr3 + Rr3·R3 + R3·!Rd3                (half-borrow)
//   S = N XOR V                                    (sign flag)
//   V = Rd7·!Rr7·!R7 + !Rd7·Rr7·R7                 (signed overflow)
//   N = R7                                         (result MSB)
//   Z = (R == 0)
//   C = !Rd7·Rr7 + Rr7·R7 + R7·!Rd7                (unsigned borrow)
//
// Critical contrast with RP2040 SUBS: AVR `C = 1` on subtract means
// *borrow happened*, opposite of ARM's "no borrow" convention. See
// `core/src/isa_spec/bv.rs::sub_with_borrow_u8` for the helper the
// properties call.

/// Setup wrapper for AVR `SUB Rd, Rr`. See [`avr_setup_rd_rr`] for the
/// shared assembly logic.
fn setup_avr_sub(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr(state, ops, 0x1800);
}

/// S flag consistency check for SUB: encodes the generic `S == N XOR V` rule
/// without duplicating the per-flag reference formulas. The per-flag
/// N / V properties already verify N and V against the datasheet
/// independently, so this check catches the remaining failure mode
/// where S is miswired from {N, V}.
fn prop_sub_flag_s(
    _pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected_s = post.cpu.flag(SREG_N) ^ post.cpu.flag(SREG_V);
    if post.cpu.flag(SREG_S) == expected_s {
        Ok(())
    } else {
        Err(PropFailure::new("AVR SUB S flag mismatch (S != N XOR V)"))
    }
}

const AVR_SUB_ENCODING: Encoding = Encoding {
    // SUB Rd, Rr: 0001 10rd dddd rrrr → 0x1800 base
    base: 0x0000_1800,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "d",
            bits: &[BitRange { lsb: 4, width: 5 }],
        },
        OperandField {
            name: "r",
            bits: &[BitRange { lsb: 9, width: 1 }, BitRange { lsb: 0, width: 4 }],
        },
    ],
};

const AVR_SUB_OPERANDS: &[OperandDef] = &[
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

const AVR_SUB_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd - Rr (mod 256)",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                pre.cpu.r[d].wrapping_sub(pre.cpu.r[r]) as u64
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                let (_, z) = nz_u8(result);
                z
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                let (n, _) = nz_u8(result);
                n
            },
        },
    },
    Property {
        name: "C flag (AVR convention: 1 = borrow)",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (_, borrow, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                borrow
            },
        },
    },
    Property {
        name: "V flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (_, _, overflow) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                overflow
            },
        },
    },
    Property {
        name: "H flag (half-borrow)",
        check: PropertyCheck::FlagEq {
            flag: SREG_H,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let rd = pre.cpu.r[d];
                let rr = pre.cpu.r[r];
                let (result, _, _) = sub_with_borrow_u8(rd, rr, false);
                half_borrow_sub_u8(rd, rr, result)
            },
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_sub_flag_s),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// ATmega328P `SUB Rd, Rr` specification.
pub const AVR_SUB: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR SUB (Rd, Rr)",
    encoding: AVR_SUB_ENCODING,
    operands: AVR_SUB_OPERANDS,
    setup: setup_avr_sub,
    execute: avr_execute_rd_rr,
    properties: AVR_SUB_PROPERTIES,
};

// ---------------------------------------------------------------------------
// AVR `AND Rd, Rr` — Phase S-2 Step 3 logic sibling, first "V cleared"
// spec on AVR.
// ---------------------------------------------------------------------------
//
// Encoding: `0010 00rd dddd rrrr` → 0x2000 base. Split field for `r`
// (same as ADD/SUB).
//
// Per ATmega328P datasheet §6.4.6:
//   Rd ← Rd & Rr
//   S = N XOR V    (with V = 0, so S = N)
//   V = 0          (always cleared)
//   N = R7
//   Z = (R == 0)
//   C unchanged
//   H unchanged
//
// The "V = 0 always" and "C / H unchanged" properties stress a
// different predicate shape than the arithmetic specs (ADD/SUB): one
// flag is forced to a constant, two are preserved from pre-state, and
// two are derived from the result. First AVR spec with a `const 0`
// property.

/// Setup wrapper for AVR `AND Rd, Rr`. See [`avr_setup_rd_rr`] for the
/// shared assembly logic.
fn setup_avr_and(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr(state, ops, 0x2000);
}

fn prop_and_flag_s(
    _pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    // With V = 0, S = N XOR V = N. Check the N XOR V invariant (which
    // reduces to S == N) rather than hardcoding S == N so this stays
    // consistent with the generic rule.
    let expected_s = post.cpu.flag(SREG_N) ^ post.cpu.flag(SREG_V);
    if post.cpu.flag(SREG_S) == expected_s {
        Ok(())
    } else {
        Err(PropFailure::new("AVR AND S flag mismatch (S != N XOR V)"))
    }
}

const AVR_AND_ENCODING: Encoding = Encoding {
    // AND Rd, Rr: 0010 00rd dddd rrrr → 0x2000 base
    base: 0x0000_2000,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "d",
            bits: &[BitRange { lsb: 4, width: 5 }],
        },
        OperandField {
            name: "r",
            bits: &[BitRange { lsb: 9, width: 1 }, BitRange { lsb: 0, width: 4 }],
        },
    ],
};

const AVR_AND_OPERANDS: &[OperandDef] = &[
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

const AVR_AND_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd & Rr",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                (pre.cpu.r[d] & pre.cpu.r[r]) as u64
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let result = pre.cpu.r[d] & pre.cpu.r[r];
                let (n, _) = nz_u8(result);
                n
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let result = pre.cpu.r[d] & pre.cpu.r[r];
                let (_, z) = nz_u8(result);
                z
            },
        },
    },
    Property {
        name: "V flag cleared (= 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |_pre: &AvrTestState, _ops: &[u64]| false,
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_and_flag_s),
    },
    Property {
        name: "C flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_C),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// ATmega328P `AND Rd, Rr` specification.
pub const AVR_AND: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR AND (Rd, Rr)",
    encoding: AVR_AND_ENCODING,
    operands: AVR_AND_OPERANDS,
    setup: setup_avr_and,
    execute: avr_execute_rd_rr,
    properties: AVR_AND_PROPERTIES,
};

// ---------------------------------------------------------------------------
// AVR `EOR Rd, Rr` — Phase S-2 Step 5 (logic sibling of AND)
// ---------------------------------------------------------------------------
//
// Encoding: `0010 01rd dddd rrrr` → 0x2400 base. Same split-field
// layout and flag semantics as AND: N/Z from result, V=0, S=N^V,
// C/H unchanged. The only difference is the operator (XOR) and base.

/// Setup wrapper for AVR `EOR Rd, Rr`. See [`avr_setup_rd_rr`].
fn setup_avr_eor(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr(state, ops, 0x2400);
}

fn prop_eor_flag_s(
    _pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected_s = post.cpu.flag(SREG_N) ^ post.cpu.flag(SREG_V);
    if post.cpu.flag(SREG_S) == expected_s {
        Ok(())
    } else {
        Err(PropFailure::new("AVR EOR S flag mismatch (S != N XOR V)"))
    }
}

const AVR_EOR_ENCODING: Encoding = Encoding {
    base: 0x0000_2400,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "d",
            bits: &[BitRange { lsb: 4, width: 5 }],
        },
        OperandField {
            name: "r",
            bits: &[BitRange { lsb: 9, width: 1 }, BitRange { lsb: 0, width: 4 }],
        },
    ],
};

const AVR_EOR_OPERANDS: &[OperandDef] = &[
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

const AVR_EOR_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd ^ Rr",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                (pre.cpu.r[d] ^ pre.cpu.r[r]) as u64
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let result = pre.cpu.r[d] ^ pre.cpu.r[r];
                let (n, _) = nz_u8(result);
                n
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let result = pre.cpu.r[d] ^ pre.cpu.r[r];
                let (_, z) = nz_u8(result);
                z
            },
        },
    },
    Property {
        name: "V flag cleared (= 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |_pre: &AvrTestState, _ops: &[u64]| false,
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_eor_flag_s),
    },
    Property {
        name: "C flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_C),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// ATmega328P `EOR Rd, Rr` specification.
pub const AVR_EOR: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR EOR (Rd, Rr)",
    encoding: AVR_EOR_ENCODING,
    operands: AVR_EOR_OPERANDS,
    setup: setup_avr_eor,
    execute: avr_execute_rd_rr,
    properties: AVR_EOR_PROPERTIES,
};

// ---------------------------------------------------------------------------
// AVR `OR Rd, Rr` — Phase S-2 Step 5 (logic sibling of AND)
// ---------------------------------------------------------------------------
//
// Encoding: `0010 10rd dddd rrrr` → 0x2800 base. Same flag semantics
// as AND/EOR.

/// Setup wrapper for AVR `OR Rd, Rr`. See [`avr_setup_rd_rr`].
fn setup_avr_or(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr(state, ops, 0x2800);
}

fn prop_or_flag_s(
    _pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected_s = post.cpu.flag(SREG_N) ^ post.cpu.flag(SREG_V);
    if post.cpu.flag(SREG_S) == expected_s {
        Ok(())
    } else {
        Err(PropFailure::new("AVR OR S flag mismatch (S != N XOR V)"))
    }
}

const AVR_OR_ENCODING: Encoding = Encoding {
    base: 0x0000_2800,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "d",
            bits: &[BitRange { lsb: 4, width: 5 }],
        },
        OperandField {
            name: "r",
            bits: &[BitRange { lsb: 9, width: 1 }, BitRange { lsb: 0, width: 4 }],
        },
    ],
};

const AVR_OR_OPERANDS: &[OperandDef] = &[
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

const AVR_OR_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd | Rr",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                (pre.cpu.r[d] | pre.cpu.r[r]) as u64
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let result = pre.cpu.r[d] | pre.cpu.r[r];
                let (n, _) = nz_u8(result);
                n
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let result = pre.cpu.r[d] | pre.cpu.r[r];
                let (_, z) = nz_u8(result);
                z
            },
        },
    },
    Property {
        name: "V flag cleared (= 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |_pre: &AvrTestState, _ops: &[u64]| false,
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_or_flag_s),
    },
    Property {
        name: "C flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_C),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// ATmega328P `OR Rd, Rr` specification.
pub const AVR_OR: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR OR (Rd, Rr)",
    encoding: AVR_OR_ENCODING,
    operands: AVR_OR_OPERANDS,
    setup: setup_avr_or,
    execute: avr_execute_rd_rr,
    properties: AVR_OR_PROPERTIES,
};

// ---------------------------------------------------------------------------
// AVR `MOV Rd, Rr` — Phase S-2 Step 6 (register copy, no flag effect)
// ---------------------------------------------------------------------------
//
// Encoding: `0010 11rd dddd rrrr` → 0x2C00 base. Operation: `Rd ← Rr`.
// **No SREG flag is touched** — this is the first AVR spec with a
// whole-SREG "unchanged" property. The property shape is a single
// equality check on the entire SREG byte rather than 8 per-flag
// properties, matching the datasheet's concise "flags: not affected"
// specification.

fn setup_avr_mov(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr(state, ops, 0x2C00);
}

fn prop_mov_sreg_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.cpu.sreg == pre.cpu.sreg {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AVR MOV modified SREG (all 8 flags must be unchanged)",
        ))
    }
}

const AVR_MOV_ENCODING: Encoding = Encoding {
    base: 0x0000_2C00,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "d",
            bits: &[BitRange { lsb: 4, width: 5 }],
        },
        OperandField {
            name: "r",
            bits: &[BitRange { lsb: 9, width: 1 }, BitRange { lsb: 0, width: 4 }],
        },
    ],
};

const AVR_MOV_OPERANDS: &[OperandDef] = &[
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

const AVR_MOV_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == pre.Rr",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let r = ops[1] as usize;
                pre.cpu.r[r] as u64
            },
        },
    },
    Property {
        name: "SREG entirely unchanged (all 8 flags)",
        check: PropertyCheck::Custom(prop_mov_sreg_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// ATmega328P `MOV Rd, Rr` specification.
pub const AVR_MOV: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR MOV (Rd, Rr)",
    encoding: AVR_MOV_ENCODING,
    operands: AVR_MOV_OPERANDS,
    setup: setup_avr_mov,
    execute: avr_execute_rd_rr,
    properties: AVR_MOV_PROPERTIES,
};

// ---------------------------------------------------------------------------
// AVR `CP Rd, Rr` — Phase S-2 Step 6 (flag-only compare)
// ---------------------------------------------------------------------------
//
// Encoding: `0001 01rd dddd rrrr` → 0x1400 base. Operation: compute
// `Rd - Rr` and update H/S/V/N/Z/C flags **without writing the
// result**. Shares [`sub_with_borrow_u8`] + [`half_borrow_sub_u8`]
// with AVR SUB for the reference formulas; the only differences are
// (a) no register writeback, (b) C uses AVR's "borrow happened"
// convention (same as SUB), and (c) the spec explicitly asserts both
// `r[d]` and `r[r]` are unchanged — the latter only fails if there's
// an impl bug.

fn setup_avr_cp(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr(state, ops, 0x1400);
}

fn prop_cp_flag_s(
    _pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected_s = post.cpu.flag(SREG_N) ^ post.cpu.flag(SREG_V);
    if post.cpu.flag(SREG_S) == expected_s {
        Ok(())
    } else {
        Err(PropFailure::new("AVR CP S flag mismatch (S != N XOR V)"))
    }
}

const AVR_CP_ENCODING: Encoding = Encoding {
    base: 0x0000_1400,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "d",
            bits: &[BitRange { lsb: 4, width: 5 }],
        },
        OperandField {
            name: "r",
            bits: &[BitRange { lsb: 9, width: 1 }, BitRange { lsb: 0, width: 4 }],
        },
    ],
};

const AVR_CP_OPERANDS: &[OperandDef] = &[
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

const AVR_CP_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "Rd unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rr unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                let (_, z) = nz_u8(result);
                z
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                let (n, _) = nz_u8(result);
                n
            },
        },
    },
    Property {
        name: "C flag (AVR convention: 1 = borrow)",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (_, borrow, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                borrow
            },
        },
    },
    Property {
        name: "V flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let (_, _, overflow) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], false);
                overflow
            },
        },
    },
    Property {
        name: "H flag (half-borrow)",
        check: PropertyCheck::FlagEq {
            flag: SREG_H,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let rd = pre.cpu.r[d];
                let rr = pre.cpu.r[r];
                let (result, _, _) = sub_with_borrow_u8(rd, rr, false);
                half_borrow_sub_u8(rd, rr, result)
            },
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_cp_flag_s),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// ATmega328P `CP Rd, Rr` (flag-only compare) specification.
pub const AVR_CP: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR CP (Rd, Rr)",
    encoding: AVR_CP_ENCODING,
    operands: AVR_CP_OPERANDS,
    setup: setup_avr_cp,
    execute: avr_execute_rd_rr,
    properties: AVR_CP_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 28 — AVR carry-aware Rd, Rr family (ADC / SBC / CPC)
// ---------------------------------------------------------------------------
//
// Three carry-aware variants of the existing ADD / SUB / CP specs.
// They share encoding (`<base> | r[4]<<9 | d[4:0]<<4 | r[3:0]`) and
// the `[d, r, init_Rd, init_Rr]` operand layout, plus add a 4th env
// operand `init_C` so the carry-in / borrow-in is exercised across
// both polarities.
//
// | Mnemonic | Base   | Operation                | Z flag semantics       |
// |----------|--------|--------------------------|------------------------|
// | ADC      | 0x1C00 | r[d] = r[d] + r[r] + C   | only cleared (chain)   |
// | SBC      | 0x0800 | r[d] = r[d] - r[r] - C   | only cleared (chain)   |
// | CPC      | 0x0400 | flags from r[d] - r[r] - C; no register write | only cleared (chain) |
//
// ## Z flag "preserve" semantics
//
// Multi-byte arithmetic chains use these instructions to propagate
// carry/borrow across bytes. To keep the chain's overall Z meaningful,
// AVR specifies:
//
//     Z_post = if result == 0 { Z_pre } else { false }
//
// The spec encodes this directly via a Custom property that reads
// `pre.cpu.flag(SREG_Z)`.

/// Setup for ADC/SBC/CPC. Builds on `avr_setup_rd_rr` with an extra
/// step: seeds `SREG.C` from the env operand `init_C` so the carry-in
/// is exercised in both polarities. Operand layout:
///   `[0]` d, `[1]` r, `[2]` init_Rd, `[3]` init_Rr, `[4]` init_C (0/1)
fn avr_setup_carry_rd_rr(state: &mut AvrTestState, ops: &[u64], base: u16) {
    avr_setup_rd_rr(state, ops, base);
    let init_c = ops[4] != 0;
    state.cpu.set_flag(SREG_C, init_c);
    // Also seed pre.Z to a known polarity (alternating with init_C bit)
    // so the Z-preserve check exercises both pre.Z = true and false.
    // Since we have only 1 boolean operand for both seeds, use the LSB
    // for C and bit 1 of init_C for Z. To keep coverage clean, the
    // operand domain is 0..=3 (2 independent bits).
    let init_z = (ops[4] & 0x2) != 0;
    state.cpu.set_flag(SREG_Z, init_z);
}

const AVR_CARRY_OPERANDS: &[OperandDef] = &[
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
    OperandDef {
        // bit 0 = init_C, bit 1 = init_Z (independent polarities)
        name: "init_CZ",
        kind: OperandKind::Immediate { min: 0, max: 0x3 },
    },
];

/// Shared encoding fields for all `<opcode> Rd, Rr` AVR specs. (Same
/// layout as AVR_ADD_ENCODING.operand_fields.)
const AVR_RD_RR_FIELDS: &[OperandField] = &[
    OperandField {
        name: "d",
        bits: &[BitRange { lsb: 4, width: 5 }],
    },
    OperandField {
        name: "r",
        bits: &[BitRange { lsb: 9, width: 1 }, BitRange { lsb: 0, width: 4 }],
    },
];

// ===== ADC =====

fn setup_avr_adc(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_carry_rd_rr(state, ops, 0x1C00);
}

/// ADC `r[d] = pre.r[d] + pre.r[r] + pre.C` (mod 256). Custom because
/// the carry-in is read from `pre.cpu.flag(SREG_C)`, not an encoded
/// operand position the typed `RegEq.expected` closure could see
/// without state access.
fn prop_avr_adc_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let c_in = pre.cpu.flag(SREG_C);
    let (expected, _, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], c_in);
    if post.cpu.r[d] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADC result mismatch"))
    }
}

fn prop_avr_adc_n(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (result, _, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    let (n, _) = nz_u8(result);
    if post.cpu.flag(SREG_N) == n {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADC N flag mismatch"))
    }
}

fn prop_avr_adc_z_preserve(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (result, _, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    let expected = if result == 0 {
        pre.cpu.flag(SREG_Z)
    } else {
        false
    };
    if post.cpu.flag(SREG_Z) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AVR ADC Z mismatch (Z_post must be Z_pre when result==0, else false)",
        ))
    }
}

fn prop_avr_adc_c(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (_, carry, _) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    if post.cpu.flag(SREG_C) == carry {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADC C flag mismatch"))
    }
}

fn prop_avr_adc_v(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (_, _, overflow) = add_with_carry_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    if post.cpu.flag(SREG_V) == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADC V flag mismatch"))
    }
}

fn prop_avr_adc_h(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let rd = pre.cpu.r[d];
    let rr = pre.cpu.r[r];
    let (result, _, _) = add_with_carry_u8(rd, rr, pre.cpu.flag(SREG_C));
    let expected = half_carry_add_u8(rd, rr, result);
    if post.cpu.flag(SREG_H) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AVR ADC H flag mismatch"))
    }
}

fn prop_avr_carry_s(
    _pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = post.cpu.flag(SREG_N) ^ post.cpu.flag(SREG_V);
    if post.cpu.flag(SREG_S) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AVR S flag mismatch (S != N XOR V)"))
    }
}

const AVR_ADC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd + Rr + C (mod 256)",
        check: PropertyCheck::Custom(prop_avr_adc_result),
    },
    Property {
        name: "Z preserved when result == 0 (multi-byte chain)",
        check: PropertyCheck::Custom(prop_avr_adc_z_preserve),
    },
    Property {
        name: "N flag",
        check: PropertyCheck::Custom(prop_avr_adc_n),
    },
    Property {
        name: "C flag",
        check: PropertyCheck::Custom(prop_avr_adc_c),
    },
    Property {
        name: "V flag",
        check: PropertyCheck::Custom(prop_avr_adc_v),
    },
    Property {
        name: "H flag (half carry)",
        check: PropertyCheck::Custom(prop_avr_adc_h),
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "T unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const AVR_ADC: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR ADC (Rd, Rr)",
    encoding: Encoding {
        base: 0x0000_1C00,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_CARRY_OPERANDS,
    setup: setup_avr_adc,
    execute: avr_execute_rd_rr,
    properties: AVR_ADC_PROPERTIES,
};

// ===== SBC =====

fn setup_avr_sbc(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_carry_rd_rr(state, ops, 0x0800);
}

fn prop_avr_sbc_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let c_in = pre.cpu.flag(SREG_C);
    let (expected, _, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], c_in);
    if post.cpu.r[d] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AVR SBC result mismatch"))
    }
}

fn prop_avr_sbc_n(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    let (n, _) = nz_u8(result);
    if post.cpu.flag(SREG_N) == n {
        Ok(())
    } else {
        Err(PropFailure::new("AVR SBC N flag mismatch"))
    }
}

fn prop_avr_sbc_z_preserve(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    let expected = if result == 0 {
        pre.cpu.flag(SREG_Z)
    } else {
        false
    };
    if post.cpu.flag(SREG_Z) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AVR SBC Z mismatch (Z_post must be Z_pre when result==0, else false)",
        ))
    }
}

fn prop_avr_sbc_c(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (_, borrow, _) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    if post.cpu.flag(SREG_C) == borrow {
        Ok(())
    } else {
        Err(PropFailure::new("AVR SBC C flag mismatch"))
    }
}

fn prop_avr_sbc_v(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let (_, _, overflow) = sub_with_borrow_u8(pre.cpu.r[d], pre.cpu.r[r], pre.cpu.flag(SREG_C));
    if post.cpu.flag(SREG_V) == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("AVR SBC V flag mismatch"))
    }
}

fn prop_avr_sbc_h(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let rd = pre.cpu.r[d];
    let rr = pre.cpu.r[r];
    let (result, _, _) = sub_with_borrow_u8(rd, rr, pre.cpu.flag(SREG_C));
    let expected = half_borrow_sub_u8(rd, rr, result);
    if post.cpu.flag(SREG_H) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AVR SBC H flag mismatch"))
    }
}

const AVR_SBC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd - Rr - C (mod 256)",
        check: PropertyCheck::Custom(prop_avr_sbc_result),
    },
    Property {
        name: "Z preserved when result == 0",
        check: PropertyCheck::Custom(prop_avr_sbc_z_preserve),
    },
    Property {
        name: "N flag",
        check: PropertyCheck::Custom(prop_avr_sbc_n),
    },
    Property {
        name: "C flag (borrow)",
        check: PropertyCheck::Custom(prop_avr_sbc_c),
    },
    Property {
        name: "V flag",
        check: PropertyCheck::Custom(prop_avr_sbc_v),
    },
    Property {
        name: "H flag (half borrow)",
        check: PropertyCheck::Custom(prop_avr_sbc_h),
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "T unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const AVR_SBC: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR SBC (Rd, Rr)",
    encoding: Encoding {
        base: 0x0000_0800,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_CARRY_OPERANDS,
    setup: setup_avr_sbc,
    execute: avr_execute_rd_rr,
    properties: AVR_SBC_PROPERTIES,
};

// ===== CPC =====
//
// Like SBC but no register writeback. Reuses the SBC reference flag
// computations (borrow + half-borrow + N/Z/V/S) and adds a Custom
// property that Rd is unchanged.

fn setup_avr_cpc(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_carry_rd_rr(state, ops, 0x0400);
}

fn prop_avr_cpc_rd_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    if pre.cpu.r[d] == post.cpu.r[d] {
        Ok(())
    } else {
        Err(PropFailure::new("AVR CPC must not modify Rd"))
    }
}

const AVR_CPC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "Rd unchanged (no register writeback)",
        check: PropertyCheck::Custom(prop_avr_cpc_rd_unchanged),
    },
    Property {
        name: "Rr unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "Z preserved when Rd - Rr - C == 0",
        check: PropertyCheck::Custom(prop_avr_sbc_z_preserve),
    },
    Property {
        name: "N flag",
        check: PropertyCheck::Custom(prop_avr_sbc_n),
    },
    Property {
        name: "C flag (borrow)",
        check: PropertyCheck::Custom(prop_avr_sbc_c),
    },
    Property {
        name: "V flag",
        check: PropertyCheck::Custom(prop_avr_sbc_v),
    },
    Property {
        name: "H flag (half borrow)",
        check: PropertyCheck::Custom(prop_avr_sbc_h),
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "T unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const AVR_CPC: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR CPC (Rd, Rr)",
    encoding: Encoding {
        base: 0x0000_0400,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_CARRY_OPERANDS,
    setup: setup_avr_cpc,
    execute: avr_execute_rd_rr,
    properties: AVR_CPC_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 29 — AVR system instructions (NOP / SLEEP / BREAK / WDR)
// ---------------------------------------------------------------------------
//
// Four single-word, no-operand instructions that the RP2040 emulator
// treats as NOPs (no observable side effect):
//
// | Mnemonic | Word   | Architectural effect (deferred)        |
// |----------|--------|----------------------------------------|
// | NOP      | 0x0000 | none                                   |
// | SLEEP    | 0x9588 | enter sleep mode (placeholder NOP)     |
// | WDR      | 0x95A8 | reset watchdog (placeholder NOP)       |
// | BREAK    | 0x9598 | debug break (placeholder NOP)          |
//
// Like the RP2040 system_hint module, these specs bless the *current*
// implementation (single-cycle no-op) rather than the architectural
// behavior. The expected RP2040-style "deferred until proper impl"
// note doesn't apply here because none of the AVR sleep/watchdog/
// debug paths affect register or flag state in any plausible
// implementation — `r0..r31` and `SREG` are untouched in all forms.
// What might change later is timing (sleep duration, watchdog
// reset). The spec captures only register/flag/PC invariants, which
// a future timing-aware implementation would still satisfy.
//
// ## Operand-driven coverage
//
// Without env operands, every test would start with the default
// `AvrTestState` (all GPRs = 0, SREG = 0). That collapses the
// "preserves *" properties into trivially-passing `false → false`
// checks. Each spec carries:
//   - `seed_salt` (u32): deterministically drives `r0..r31` per index
//   - `init_sreg` (u8): seeds all 8 SREG bits
//
// 256 cases × random salt × random sreg gives full polarity coverage
// for SREG (random over [0, 256)) and broad GPR coverage.

const SYS_OP_SEED_SALT: usize = 0;
const SYS_OP_INIT_SREG: usize = 1;

const AVR_SYS_FIELDS: &[OperandField] = &[];

const AVR_SYS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "seed_salt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

/// Derive a deterministic per-register byte from a 32-bit salt.
fn derive_avr_reg_byte(salt: u32, idx: u8) -> u8 {
    salt.wrapping_mul(0x9E37_79B1)
        .wrapping_add(idx as u32 * 31)
        .rotate_left(idx as u32 & 0x1F) as u8
}

fn prop_avr_all_regs_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.r != post.cpu.r {
        Err(PropFailure::new(
            "AVR system instruction must not modify any GPR (r0..r31)",
        ))
    } else {
        Ok(())
    }
}

fn prop_avr_sreg_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.sreg == post.cpu.sreg {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AVR system instruction must not modify any SREG bit",
        ))
    }
}

fn prop_avr_sp_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.sp == post.cpu.sp {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AVR system instruction must not modify SP",
        ))
    }
}

const AVR_SYS_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "all GPRs (r0..r31) unchanged",
        check: PropertyCheck::Custom(prop_avr_all_regs_unchanged),
    },
    Property {
        name: "all SREG bits unchanged",
        check: PropertyCheck::Custom(prop_avr_sreg_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_avr_sp_unchanged),
    },
    Property {
        name: "PC advances by 1 word (2 bytes)",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// Setup wrapper: writes the given encoded word to flash[0..2] then
/// delegates to the common operand-seeded setup.
fn setup_avr_sys_with_word(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64], word: u16) {
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    let salt = ops[SYS_OP_SEED_SALT] as u32;
    let init_sreg = ops[SYS_OP_INIT_SREG] as u8;
    state.cpu.pc = 0;
    for i in 0u8..32 {
        state.cpu.r[i as usize] = derive_avr_reg_byte(salt, i);
    }
    state.cpu.sreg = init_sreg;
}

fn setup_avr_nop(state: &mut AvrTestState, bus: &mut MockBus, ops: &[u64]) {
    setup_avr_sys_with_word(state, bus, ops, 0x0000);
}

fn setup_avr_sleep(state: &mut AvrTestState, bus: &mut MockBus, ops: &[u64]) {
    setup_avr_sys_with_word(state, bus, ops, 0x9588);
}

fn setup_avr_wdr(state: &mut AvrTestState, bus: &mut MockBus, ops: &[u64]) {
    setup_avr_sys_with_word(state, bus, ops, 0x95A8);
}

fn setup_avr_break(state: &mut AvrTestState, bus: &mut MockBus, ops: &[u64]) {
    setup_avr_sys_with_word(state, bus, ops, 0x9598);
}

// Note: encoding.base is 0 because the runner's assembler OR-s the
// operand bits into base — but these specs have no encoded operands
// (operand_fields is empty), so the assembled word is just `base`.
// The setup wrappers above hand-write the actual instruction word
// into flash. We use `base = <word>` here to keep the spec_validator
// happy and match the executor's first-word fetch.

pub const AVR_NOP: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR NOP",
    encoding: Encoding {
        base: 0x0000_0000,
        width: 2,
        operand_fields: AVR_SYS_FIELDS,
    },
    operands: AVR_SYS_OPERANDS,
    setup: setup_avr_nop,
    execute: avr_execute_rd_rr,
    properties: AVR_SYS_PROPERTIES,
};

pub const AVR_SLEEP: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR SLEEP",
    encoding: Encoding {
        base: 0x0000_9588,
        width: 2,
        operand_fields: AVR_SYS_FIELDS,
    },
    operands: AVR_SYS_OPERANDS,
    setup: setup_avr_sleep,
    execute: avr_execute_rd_rr,
    properties: AVR_SYS_PROPERTIES,
};

pub const AVR_WDR: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR WDR",
    encoding: Encoding {
        base: 0x0000_95A8,
        width: 2,
        operand_fields: AVR_SYS_FIELDS,
    },
    operands: AVR_SYS_OPERANDS,
    setup: setup_avr_wdr,
    execute: avr_execute_rd_rr,
    properties: AVR_SYS_PROPERTIES,
};

pub const AVR_BREAK: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR BREAK",
    encoding: Encoding {
        base: 0x0000_9598,
        width: 2,
        operand_fields: AVR_SYS_FIELDS,
    },
    operands: AVR_SYS_OPERANDS,
    setup: setup_avr_break,
    execute: avr_execute_rd_rr,
    properties: AVR_SYS_PROPERTIES,
};
