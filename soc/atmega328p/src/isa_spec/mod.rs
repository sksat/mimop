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

pub(super) use essiun_core::bus::{BusAccessor, MockBus};
pub(super) use essiun_core::isa_spec::{
    BitRange, Encoding, InstructionSpec, OperandDef, OperandField, OperandKind, PropFailure,
    Property, PropertyCheck,
    bv::{add_with_carry_u8, half_borrow_sub_u8, half_carry_add_u8, nz_u8, sub_with_borrow_u8},
};

pub(super) use crate::bus::{Atmega328pBus, AvrBusCtx};
pub(super) use crate::cpu::decode::{Decoded, decode};
pub(super) use crate::cpu::execute::execute;
pub(super) use crate::cpu::state::{
    AvrCpuState, SREG_C, SREG_H, SREG_I, SREG_N, SREG_S, SREG_T, SREG_V, SREG_Z,
};

mod arith;
mod bit_ops;
mod branch;
mod compare;
mod imm;
mod io;
mod ldst;
mod logic;
mod lpm;
mod mov;
mod skip;
mod stack;
mod system;
mod unary;
mod widearith;

pub use arith::*;
pub use bit_ops::*;
pub use branch::*;
pub use compare::*;
pub use imm::*;
pub use io::*;
pub use ldst::*;
pub use logic::*;
pub use lpm::*;
pub use mov::*;
pub use skip::*;
pub use stack::*;
pub use system::*;
pub use unary::*;
pub use widearith::*;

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
    /// Pointer-load/store specs use this 128-byte SRAM window. The
    /// pointer-aware execute adapter ([`avr_execute_pointer`]) seeds
    /// the data bus's SRAM region from this buffer pre-execute and
    /// reads it back post-execute, giving setup helpers and properties
    /// a stable place to plant and observe memory contents. Non-pointer
    /// specs ignore it (the field is initialized to zero and unused).
    ///
    /// 128 bytes is sized for LDD/STD: the displacement `q` is 6-bit
    /// (0..63) and we want the base pointer to also vary across the
    /// window, so `ptr_offset + q` can reach 126. The X/Y/Z inc/dec
    /// specs only use the first 64 bytes.
    pub sram_window: [u8; 128],
    /// Base address of [`sram_window`] in the AVR data address space.
    /// Defaults to `0x0100` (start of ATmega328P SRAM). Setup helpers
    /// for pointer specs choose pointer values relative to this base.
    pub sram_window_base: u16,
    /// I/O register mirror covering data-bus addresses `0x0020..=0x005F`
    /// (the 6-bit IN/OUT operand range). The IN/OUT execute adapter
    /// loads these into the bus's `io_regs` pre-execute and reads them
    /// back post-execute, giving setup helpers / properties a stable
    /// place to plant and observe I/O state. Non-IN/OUT specs leave
    /// it at the zero default; the adapter that doesn't use I/O simply
    /// doesn't touch it.
    pub io_window: [u8; 64],
    /// Mirror of the bus's `pinx_written` array (write-1-to-toggle
    /// staging for PINB/PINC/PIND). The I/O execute adapter reads
    /// these post-execute via [`Atmega328pBus::pinx_toggle`] so
    /// CBI/SBI properties can verify the toggle-mask path on PINx
    /// addresses (where writes are diverted away from `io_regs`).
    /// Index: 0 = PINB (data 0x23), 1 = PINC (0x26), 2 = PIND (0x29).
    pub pinx_window: [u8; 3],
    /// Companion to [`pinx_window`]: tracks whether each PINx port
    /// was written during the instruction. Used by CBI/SBI properties
    /// to distinguish "no write happened" from "write of zero".
    pub pinx_dirty: [bool; 3],
}

impl AvrTestState {
    pub fn new() -> Self {
        Self {
            cpu: AvrCpuState::new(),
            flash: [0u8; 16],
            sram_window: [0u8; 128],
            sram_window_base: 0x0100,
            io_window: [0u8; 64],
            pinx_window: [0u8; 3],
            pinx_dirty: [false; 3],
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
// Per-spec setup wrappers were previously required because `SetupFn<S>`
// is a 3-argument fn pointer. Const generics solve this: the
// [`setup_avr_rd_rr`] / [`setup_avr_carry_rd_rr`] helpers below are
// generic over `const BASE: u16`, so each spec instantiates them with
// its own base (e.g. `setup_avr_rd_rr::<0x0C00>`) and the resulting
// monomorphisation coerces directly to a `SetupFn<S>` fn pointer in
// const context — no per-spec wrapper needed.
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
pub(super) fn avr_setup_rd_rr_inner(state: &mut AvrTestState, ops: &[u64], base: u16) {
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
pub(super) fn avr_execute_rd_rr(state: &mut AvrTestState, _mock_bus: &mut MockBus) {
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

/// Const-generic setup helper for non-carry AVR Rd/Rr specs.
/// `BASE` is the encoding base word (e.g., 0x0C00 for ADD). Instantiating
/// this with a specific `BASE` yields a fn pointer compatible with
/// `SetupFn<AvrTestState>`, eliminating the need for per-spec wrappers.
pub(super) fn setup_avr_rd_rr<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_rd_rr_inner(state, ops, BASE);
}

/// Const-generic setup helper for carry-aware AVR Rd/Rr specs (ADC/SBC/CPC).
/// `BASE` is the encoding base word (e.g., 0x1C00 for ADC).
pub(super) fn setup_avr_carry_rd_rr<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_carry_rd_rr_inner(state, ops, BASE);
}

/// Shared 4-operand layout for non-carry AVR `<opcode> Rd, Rr` specs:
/// `[d, r, init_Rd, init_Rr]`. ADC/SBC/CPC use [`AVR_CARRY_OPERANDS`]
/// instead (5 operands, with `init_CZ`).
pub(super) const AVR_RD_RR_OPERANDS: &[OperandDef] = &[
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

/// Encoded fields for `MULSU Rd, Rr` (Step 59). `d_raw` at bits[6:4]
/// and `r_raw` at bits[2:0] map to actual registers `16 + raw`, so
/// both ∈ R16..R23 (3-bit fields, narrower than MULS's 4-bit). Bits
/// 7 and 3 are fixed at 0 in the encoding base (those bits select
/// FMULS / FMULSU in the wider 0x03xx family).
pub(super) const AVR_MULSU_FIELDS: &[OperandField] = &[
    OperandField {
        name: "d_raw",
        bits: &[BitRange { lsb: 4, width: 3 }],
    },
    OperandField {
        name: "r_raw",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
];

pub(super) const AVR_MULSU_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d_raw",
        kind: OperandKind::Immediate { min: 0, max: 7 },
    },
    OperandDef {
        name: "r_raw",
        kind: OperandKind::Immediate { min: 0, max: 7 },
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

#[inline]
pub(super) fn mulsu_d_reg(ops: &[u64]) -> usize {
    (ops[0] as usize) + 16
}

#[inline]
pub(super) fn mulsu_r_reg(ops: &[u64]) -> usize {
    (ops[1] as usize) + 16
}

/// Const-generic setup for the 0x03xx family (MULSU / FMUL / FMULS /
/// FMULSU). All four share the 3-bit `d_raw` / `r_raw` operand layout
/// and the R16..R23 register mapping; only the encoding `BASE` and
/// the executor-side multiplication semantics differ.
pub(super) fn setup_avr_mulsu_family<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    let d_raw = ops[0] as u16 & 0x07;
    let r_raw = ops[1] as u16 & 0x07;
    let init_rd = ops[2] as u8;
    let init_rr = ops[3] as u8;

    let word: u16 = BASE | (d_raw << 4) | r_raw;
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.r[(d_raw as usize) + 16] = init_rd;
    if d_raw != r_raw {
        state.cpu.r[(r_raw as usize) + 16] = init_rr;
    }
}

/// Encoded fields for `MULS Rd, Rr` (Step 58). `d_raw` at bits[7:4]
/// and `r_raw` at bits[3:0] map to actual registers `16 + raw`, so
/// both ∈ R16..R31. The result lands in R1:R0 (implicit).
pub(super) const AVR_MULS_FIELDS: &[OperandField] = &[
    OperandField {
        name: "d_raw",
        bits: &[BitRange { lsb: 4, width: 4 }],
    },
    OperandField {
        name: "r_raw",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
];

pub(super) const AVR_MULS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d_raw",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
    OperandDef {
        name: "r_raw",
        kind: OperandKind::Immediate { min: 0, max: 15 },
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

#[inline]
pub(super) fn muls_d_reg(ops: &[u64]) -> usize {
    (ops[0] as usize) + 16
}

#[inline]
pub(super) fn muls_r_reg(ops: &[u64]) -> usize {
    (ops[1] as usize) + 16
}

pub(super) fn setup_avr_muls(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    let d_raw = ops[0] as u16 & 0x0F;
    let r_raw = ops[1] as u16 & 0x0F;
    let init_rd = ops[2] as u8;
    let init_rr = ops[3] as u8;

    let word: u16 = 0x0200 | (d_raw << 4) | r_raw;
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.r[(d_raw as usize) + 16] = init_rd;
    // Aliasing (d_raw == r_raw): second write skipped so the source
    // register holds init_Rd consistently.
    if d_raw != r_raw {
        state.cpu.r[(r_raw as usize) + 16] = init_rr;
    }
}

/// Operand layout for `MUL Rd, Rr` (Step 57). Restricts both Rd and
/// Rr to 2..=31, excluding R0/R1 — the implicit destination pair —
/// to avoid the aliasing case where the source register is also
/// part of the result destination. The unaliased range still
/// exercises every encoded `(r[4], d[4:0], r[3:0])` bit position.
pub(super) const AVR_MUL_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d",
        kind: OperandKind::Immediate { min: 2, max: 31 },
    },
    OperandDef {
        name: "r",
        kind: OperandKind::Immediate { min: 2, max: 31 },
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

pub(super) const AVR_CARRY_OPERANDS: &[OperandDef] = &[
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

/// Shared encoding fields for all `<opcode> Rd, Rr` AVR specs:
/// `d[4:0]` at bits[8:4] (contiguous), `r[4]` at bit 9 + `r[3:0]` at
/// bits[3:0] (split, MSB-first).
pub(super) const AVR_RD_RR_FIELDS: &[OperandField] = &[
    OperandField {
        name: "d",
        bits: &[BitRange { lsb: 4, width: 5 }],
    },
    OperandField {
        name: "r",
        bits: &[BitRange { lsb: 9, width: 1 }, BitRange { lsb: 0, width: 4 }],
    },
];

/// Setup for ADC/SBC/CPC. Builds on [`avr_setup_rd_rr_inner`] with an
/// extra step: seeds `SREG.C` from the env operand `init_C` so the
/// carry-in is exercised in both polarities. Operand layout:
///   `[0]` d, `[1]` r, `[2]` init_Rd, `[3]` init_Rr, `[4]` init_C (0/1)
pub(super) fn avr_setup_carry_rd_rr_inner(state: &mut AvrTestState, ops: &[u64], base: u16) {
    avr_setup_rd_rr_inner(state, ops, base);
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

/// S flag **consistency** check shared across every flag-updating AVR
/// spec: verifies that `post.S == post.N XOR post.V` as required by AVR ISA
/// (S is always defined as N⊕V for every flag-updating instruction).
///
/// **Note**: this property is a post-state consistency check, not a
/// forall reference comparison. If the emulator miscalculates both N
/// and V symmetrically, this check will not catch the error. The
/// per-flag N / V properties (which *do* compare against the
/// `bv::add_with_carry_u8` / `sub_with_borrow_u8` reference) catch that
/// case. Together they ensure both individual flag correctness and S
/// consistency.
pub(super) fn prop_avr_carry_s(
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

/// Derive a deterministic per-register byte from a 32-bit salt.
pub(super) fn derive_avr_reg_byte(salt: u32, idx: u8) -> u8 {
    salt.wrapping_mul(0x9E37_79B1)
        .wrapping_add(idx as u32 * 31)
        .rotate_left(idx as u32 & 0x1F) as u8
}

// ---------------------------------------------------------------------------
// Family macros — eliminate boilerplate in spec const definitions
// ---------------------------------------------------------------------------
//
// These mirror the precedent set by `ext_spec!` (extend_reverse.rs) and
// `shift_spec!` (shift_reg.rs) on the RP2040 side. Each macro folds the
// 10-line `InstructionSpec { ... }` boilerplate into a single line, with
// the encoding `base` written exactly once (it's used both in
// `Encoding.base` and as the const-generic argument to the `setup_*`
// helper).

/// Build a non-carry AVR `<opcode> Rd, Rr` spec. Used by ADD, SUB, AND,
/// EOR, OR, MOV, CP — every two-register family that does not depend on
/// pre-state SREG flags.
macro_rules! avr_rd_rr_spec {
    ($name:ident, $display:expr, $base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base as u32,
                width: 2,
                operand_fields: AVR_RD_RR_FIELDS,
            },
            operands: AVR_RD_RR_OPERANDS,
            setup: setup_avr_rd_rr::<$base>,
            execute: avr_execute_rd_rr,
            properties: $properties,
        };
    };
}
pub(super) use avr_rd_rr_spec;

/// Build a carry-aware AVR `<opcode> Rd, Rr` spec. Used by ADC, SBC, CPC
/// — the families that read SREG.C as a carry-in.
macro_rules! avr_carry_rd_rr_spec {
    ($name:ident, $display:expr, $base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base as u32,
                width: 2,
                operand_fields: AVR_RD_RR_FIELDS,
            },
            operands: AVR_CARRY_OPERANDS,
            setup: setup_avr_carry_rd_rr::<$base>,
            execute: avr_execute_rd_rr,
            properties: $properties,
        };
    };
}
pub(super) use avr_carry_rd_rr_spec;

/// Build a no-operand AVR system spec (NOP / SLEEP / WDR / BREAK). The
/// 16-bit `$word` is the full instruction word (these specs have no
/// encoded operand fields, so the encoding base equals the word).
/// Relies on `AVR_SYS_FIELDS`, `AVR_SYS_OPERANDS`, `AVR_SYS_PROPERTIES`,
/// and `setup_avr_sys` being in scope at the call site.
macro_rules! avr_sys_spec {
    ($name:ident, $display:expr, $word:literal) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $word as u32,
                width: 2,
                operand_fields: AVR_SYS_FIELDS,
            },
            operands: AVR_SYS_OPERANDS,
            setup: setup_avr_sys::<$word>,
            execute: avr_execute_rd_rr,
            properties: AVR_SYS_PROPERTIES,
        };
    };
}
pub(super) use avr_sys_spec;

// ---------------------------------------------------------------------------
// Single-register (Rd-only) family — encoding `1001_010d_dddd_xxxx`
// ---------------------------------------------------------------------------
//
// COM/NEG/SWAP/INC/DEC/ASR/LSR/ROR all share this layout: a 5-bit `d`
// at bits[8:4], with the low 4 bits selecting the opcode. ROR additionally
// reads pre-state SREG.C, so it carries an extra `init_C` env operand.

/// Encoded operand fields for AVR Rd-only instructions: just `d` at
/// bits[8:4] (contiguous, 5 bits → 0..31).
pub(super) const AVR_RD_FIELDS: &[OperandField] = &[OperandField {
    name: "d",
    bits: &[BitRange { lsb: 4, width: 5 }],
}];

/// Operand layout `[d, init_Rd]` for COM/NEG/SWAP/INC/DEC/ASR/LSR.
pub(super) const AVR_RD_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d",
        kind: OperandKind::Register { max: 31 },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

/// Operand layout `[d, init_Rd, init_C]` for ROR (pre-state C feeds into
/// the rotate-through-carry).
pub(super) const AVR_RD_C_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d",
        kind: OperandKind::Register { max: 31 },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

pub(super) fn avr_setup_rd_inner(state: &mut AvrTestState, ops: &[u64], base: u16) {
    let d = ops[0] as u8;
    let init_rd = ops[1] as u8;
    let word: u16 = base | ((d as u16 & 0x1F) << 4);
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.r[d as usize] = init_rd;
}

/// Const-generic setup for AVR Rd-only specs without carry dependency.
pub(super) fn setup_avr_rd<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_rd_inner(state, ops, BASE);
}

/// Const-generic setup for AVR Rd-only specs that read pre-state SREG.C
/// (currently only ROR). Seeds C from `ops[2]` after the common Rd init.
pub(super) fn setup_avr_rd_with_c<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_rd_inner(state, ops, BASE);
    state.cpu.set_flag(SREG_C, ops[2] != 0);
}

/// Build a single-register AVR spec with the standard `[d, init_Rd]`
/// operand layout.
macro_rules! avr_rd_spec {
    ($name:ident, $display:expr, $base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base as u32,
                width: 2,
                operand_fields: AVR_RD_FIELDS,
            },
            operands: AVR_RD_OPERANDS,
            setup: setup_avr_rd::<$base>,
            execute: avr_execute_rd_rr,
            properties: $properties,
        };
    };
}
pub(super) use avr_rd_spec;

/// Build a single-register AVR spec that depends on pre-state SREG.C
/// (currently ROR). Adds an `init_C` env operand to the layout.
macro_rules! avr_rd_with_c_spec {
    ($name:ident, $display:expr, $base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base as u32,
                width: 2,
                operand_fields: AVR_RD_FIELDS,
            },
            operands: AVR_RD_C_OPERANDS,
            setup: setup_avr_rd_with_c::<$base>,
            execute: avr_execute_rd_rr,
            properties: $properties,
        };
    };
}
pub(super) use avr_rd_with_c_spec;

// ---------------------------------------------------------------------------
// Immediate-form (Rd, K) family — encoding `oooo_KKKK_dddd_KKKK`
// ---------------------------------------------------------------------------
//
// Six instructions share this layout: LDI, SUBI, SBCI, ORI, ANDI, CPI.
// The destination register is restricted to r16..r31 (the ATmega328P's
// "high" half), encoded as a 4-bit raw value `d_raw = d - 16` in
// bits[7:4]. The 8-bit immediate K is split: K[7:4] in bits[11:8] and
// K[3:0] in bits[3:0].
//
// Operand convention used here:
//   `ops[0]` is the *encoded* `d_raw` value (0..15). The setup helper
//   translates this to the actual register `r[d_raw + 16]`. Property
//   closures reach the register via the [`imm_d_reg`] helper. We can't
//   use `OperandKind::Register { max: 31 }` because spec_validator
//   enforces `max <= 2^field_width - 1` and the field is only 4 bits.
//   For the same reason `PropertyCheck::RegEq { reg_op }` doesn't fit
//   directly, so register-result checks use `Custom`. Flag checks use
//   the typed `FlagEq` / `FlagUnchanged` variants normally.

/// Encoded fields for AVR Rd,K immediate specs: `d_raw` at bits[7:4],
/// `K` split across bits[11:8] (K[7:4]) and bits[3:0] (K[3:0]).
pub(super) const AVR_IMM_FIELDS: &[OperandField] = &[
    OperandField {
        name: "d_raw",
        bits: &[BitRange { lsb: 4, width: 4 }],
    },
    OperandField {
        name: "K",
        bits: &[
            BitRange { lsb: 8, width: 4 }, // K[7:4]
            BitRange { lsb: 0, width: 4 }, // K[3:0]
        ],
    },
];

/// Operand layout `[d_raw, K, init_Rd]` for LDI/SUBI/ORI/ANDI/CPI.
pub(super) const AVR_IMM_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d_raw",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
    OperandDef {
        name: "K",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

/// Operand layout `[d_raw, K, init_Rd, init_CZ]` for SBCI. `init_CZ` bits
/// seed (C, Z) independently in 4 polarities (matches ADC/SBC/CPC).
pub(super) const AVR_IMM_CARRY_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d_raw",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
    OperandDef {
        name: "K",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_CZ",
        kind: OperandKind::Immediate { min: 0, max: 0x3 },
    },
];

/// Translate the encoded `d_raw` operand to the actual register index
/// (`d_raw + 16`). Used by Custom property helpers to access pre/post
/// register state.
#[inline]
pub(super) fn imm_d_reg(ops: &[u64]) -> usize {
    (ops[0] as usize) + 16
}

pub(super) fn avr_setup_imm_inner(state: &mut AvrTestState, ops: &[u64], base: u16) {
    let d_raw = ops[0] as u16 & 0x0F;
    let k = ops[1] as u16 & 0xFF;
    let init_rd = ops[2] as u8;

    let word: u16 = base | (d_raw << 4) | ((k & 0xF0) << 4) | (k & 0x0F);
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.r[(d_raw as usize) + 16] = init_rd;
}

/// Const-generic setup for AVR Rd,K specs without carry dependency.
pub(super) fn setup_avr_imm<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_imm_inner(state, ops, BASE);
}

/// Const-generic setup for AVR Rd,K specs that read pre-state SREG.C
/// (currently only SBCI). Seeds C and Z from the 2-bit `init_CZ` env
/// operand after the common Rd,K init.
pub(super) fn setup_avr_imm_with_cz<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_imm_inner(state, ops, BASE);
    state.cpu.set_flag(SREG_C, ops[3] & 0x1 != 0);
    state.cpu.set_flag(SREG_Z, ops[3] & 0x2 != 0);
}

/// Build an AVR Rd,K spec without pre-state flag dependency
/// (LDI / SUBI / ORI / ANDI / CPI).
macro_rules! avr_imm_spec {
    ($name:ident, $display:expr, $base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base as u32,
                width: 2,
                operand_fields: AVR_IMM_FIELDS,
            },
            operands: AVR_IMM_OPERANDS,
            setup: setup_avr_imm::<$base>,
            execute: avr_execute_rd_rr,
            properties: $properties,
        };
    };
}
pub(super) use avr_imm_spec;

/// Build an AVR Rd,K spec that reads pre-state SREG.C and Z (currently
/// only SBCI). Adds the `init_CZ` env operand.
macro_rules! avr_imm_with_cz_spec {
    ($name:ident, $display:expr, $base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base as u32,
                width: 2,
                operand_fields: AVR_IMM_FIELDS,
            },
            operands: AVR_IMM_CARRY_OPERANDS,
            setup: setup_avr_imm_with_cz::<$base>,
            execute: avr_execute_rd_rr,
            properties: $properties,
        };
    };
}
pub(super) use avr_imm_with_cz_spec;

// ---------------------------------------------------------------------------
// Skip family (CPSE / SBRC / SBRS / SBIC / SBIS) infrastructure
// ---------------------------------------------------------------------------
//
// AVR has five "conditionally skip the next instruction" instructions.
// Their PC advance is *next-instruction-size-dependent*: taken means
// `PC += 1 + next_words` (in word units), where next_words is 1 (most
// 16-bit instructions) or 2 (JMP/CALL/LDS/STS — the long-form 32-bit
// encodings). This requires:
//
//   1. A separate execute adapter that, after the skip instruction's
//      normal `execute()` returns `skip_next = true`, fetches the next
//      word(s) at the *new* PC, decodes them to learn the word count,
//      and advances PC further. [`avr_execute_skip`] below.
//
//   2. Setup helpers that not only place the skip instruction at
//      flash[0..2] but *also* place a "next instruction" filler at
//      flash[2..]. The env operand `next_word_count` (1 or 2) chooses
//      between NOP (1 word) and JMP-to-zero (2 words) so the test
//      sweeps both skip-target widths.
//
// Currently implements CPSE/SBRC/SBRS. SBIC/SBIS are deferred because
// they read I/O port memory and need MMIO-aware setup; the present
// scaffolding can be extended for them later without redesign.

/// Write a "next instruction" placeholder into `state.flash[2..]`. The
/// content is selected purely by word count — both choices are valid
/// AVR instructions that the decoder will return with the expected
/// word count, which is all the skip adapter needs.
pub(super) fn write_next_insn_filler(state: &mut AvrTestState, next_word_count: u8) {
    if next_word_count == 1 {
        // NOP at flash[2..4]
        state.flash[2..4].copy_from_slice(&0x0000_u16.to_le_bytes());
    } else {
        // JMP 0 (2-word) at flash[2..6]: 0x940C, 0x0000
        state.flash[2..4].copy_from_slice(&0x940C_u16.to_le_bytes());
        state.flash[4..6].copy_from_slice(&0x0000_u16.to_le_bytes());
    }
}

/// Execute adapter for AVR skip instructions. Differs from
/// [`avr_execute_rd_rr`] only in honoring `ExecResult.skip_next` by
/// fetching + decoding the next instruction at the post-execute PC and
/// advancing PC further by its word count.
pub(super) fn avr_execute_skip(state: &mut AvrTestState, _mock_bus: &mut MockBus) {
    let pc = state.cpu.pc as usize;
    let word1 = u16::from_le_bytes([state.flash[pc * 2], state.flash[pc * 2 + 1]]);
    let word2 = if pc * 2 + 3 < state.flash.len() {
        u16::from_le_bytes([state.flash[pc * 2 + 2], state.flash[pc * 2 + 3]])
    } else {
        0
    };

    let Decoded { insn, words } = decode(word1, word2);
    state.cpu.pc += words as u32;

    let mut avr_bus = Atmega328pBus::new();
    avr_bus.reg_shadow = state.cpu.r;
    avr_bus.clear_dirty();

    let result = execute(&mut state.cpu, &mut avr_bus, &AvrBusCtx, &state.flash, insn)
        .expect("execute should succeed on well-formed AVR skip instruction");

    for i in 0..32 {
        if avr_bus.reg_dirty[i] {
            state.cpu.r[i] = avr_bus.reg_shadow[i];
        }
    }

    // If the skip instruction triggered, decode the next instruction to
    // learn its word count, then advance PC accordingly. The next
    // instruction is *not* executed — skipping is purely a PC adjustment.
    if result.skip_next {
        let next_pc = state.cpu.pc as usize;
        let next_word1 =
            u16::from_le_bytes([state.flash[next_pc * 2], state.flash[next_pc * 2 + 1]]);
        let next_word2 = if next_pc * 2 + 3 < state.flash.len() {
            u16::from_le_bytes([state.flash[next_pc * 2 + 2], state.flash[next_pc * 2 + 3]])
        } else {
            0
        };
        let Decoded {
            words: next_words, ..
        } = decode(next_word1, next_word2);
        state.cpu.pc += next_words as u32;
    }
}

/// Compute the expected post-state PC byte address for a skip
/// instruction given the pre-state, ops, the index of the
/// `next_word_count` env operand, and a closure that decides whether
/// the skip is taken.
pub(super) fn check_skip_pc(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
    next_word_count_op: usize,
    taken: bool,
) -> Result<(), PropFailure> {
    let next_words = ops[next_word_count_op];
    let expected_words = 1 + if taken { next_words } else { 0 };
    let expected_pc = pre.cpu.pc as u64 + expected_words;
    if post.cpu.pc as u64 == expected_pc {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "skip PC mismatch (taken={}, next_words={}): expected post.pc word={}, got {}",
            taken, next_words, expected_pc, post.cpu.pc
        )))
    }
}

/// Verify every GPR (r0..r31) is unchanged. Used by every skip spec
/// (CPSE/SBRC/SBRS write no register).
pub(super) fn prop_avr_skip_all_gprs_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.r == post.cpu.r {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AVR skip instruction must not modify any GPR",
        ))
    }
}

/// Verify SREG is bit-for-bit identical pre and post. Used by every
/// skip spec (none touch flags).
pub(super) fn prop_avr_skip_sreg_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.sreg == post.cpu.sreg {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AVR skip instruction must not modify any SREG bit",
        ))
    }
}

/// Verify SP is unchanged. Used by every skip spec.
pub(super) fn prop_avr_skip_sp_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.sp == post.cpu.sp {
        Ok(())
    } else {
        Err(PropFailure::new("AVR skip instruction must not modify SP"))
    }
}

// ----- CPSE Rd, Rr — uses the AVR_RD_RR field layout + extra env operand -----

/// Operand layout for CPSE: `[d, r, init_Rd, init_Rr, next_word_count]`.
/// The first two are encoded; the trailing three are env. `next_word_count`
/// drives the filler instruction width (1 = NOP, 2 = JMP).
pub(super) const AVR_CPSE_OPERANDS: &[OperandDef] = &[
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
        name: "next_word_count",
        kind: OperandKind::Immediate { min: 1, max: 2 },
    },
];

pub(super) fn setup_avr_cpse(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr_inner(state, ops, 0x1000);
    let next_words = ops[4] as u8;
    write_next_insn_filler(state, next_words);
}

// ----- SBRC / SBRS — encoding `1111 11sr rrrr 0bbb` -----

/// Encoded fields for SBRC/SBRS: `r` at bits[8:4] (5 bits), `b` at
/// bits[2:0] (3 bits). Bit 3 is fixed at 0 in the base.
pub(super) const AVR_SBR_FIELDS: &[OperandField] = &[
    OperandField {
        name: "r",
        bits: &[BitRange { lsb: 4, width: 5 }],
    },
    OperandField {
        name: "b",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
];

pub(super) const AVR_SBR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "r",
        kind: OperandKind::Register { max: 31 },
    },
    OperandDef {
        name: "b",
        kind: OperandKind::Immediate { min: 0, max: 7 },
    },
    OperandDef {
        name: "init_Rr",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "next_word_count",
        kind: OperandKind::Immediate { min: 1, max: 2 },
    },
];

pub(super) fn avr_setup_sbr_inner(state: &mut AvrTestState, ops: &[u64], base: u16) {
    let r = ops[0] as u8;
    let b = ops[1] as u8;
    let init_rr = ops[2] as u8;
    let next_words = ops[3] as u8;

    let word: u16 = base | ((r as u16 & 0x1F) << 4) | (b as u16 & 0x07);
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    write_next_insn_filler(state, next_words);
    state.cpu.pc = 0;
    state.cpu.r[r as usize] = init_rr;
}

/// Const-generic SBRC/SBRS setup. `BASE` is `0xFC00` (SBRC) or `0xFE00`
/// (SBRS).
pub(super) fn setup_avr_sbr<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_sbr_inner(state, ops, BASE);
}

// ---------------------------------------------------------------------------
// 16-bit word-pair arithmetic (ADIW / SBIW) — encoding `1001_011x_KKdd_KKKK`
// ---------------------------------------------------------------------------
//
// Two specs (ADIW=0x9600, SBIW=0x9700) sharing a 2-bit pair selector
// `d_raw` ∈ 0..3 mapped to register pairs (R25:R24, R27:R26, R29:R28,
// R31:R30) by `actual = 24 + 2*d_raw`. The 6-bit immediate K is split
// into K[5:4] at bits[7:6] and K[3:0] at bits[3:0], with the pair
// selector tucked between them at bits[5:4].
//
// As with the imm-form family (LDI/...), the encoded `d_raw` is *not*
// the actual register index, so register-result properties use Custom.
// Flag properties continue to use FlagEq with a closure that reads the
// pair via [`widearith_real_reg`].

/// Encoded fields for ADIW/SBIW:
/// - `d_raw` at bits[5:4] (width 2)
/// - `K` split: bits[7:6] (high 2) + bits[3:0] (low 4)
pub(super) const AVR_WIDEARITH_FIELDS: &[OperandField] = &[
    OperandField {
        name: "d_raw",
        bits: &[BitRange { lsb: 4, width: 2 }],
    },
    OperandField {
        name: "K",
        bits: &[
            BitRange { lsb: 6, width: 2 }, // K[5:4]
            BitRange { lsb: 0, width: 4 }, // K[3:0]
        ],
    },
];

/// Operand layout for ADIW/SBIW: `[d_raw, K, init_pair]`. `d_raw` is
/// 0..3 (encoded); the actual pair register starts at `24 + 2*d_raw`.
/// `init_pair` seeds the full 16-bit pair value pre-execute.
pub(super) const AVR_WIDEARITH_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d_raw",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "K",
        kind: OperandKind::Immediate { min: 0, max: 0x3F },
    },
    OperandDef {
        name: "init_pair",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
];

/// Translate the encoded `d_raw` operand to the actual low-byte
/// register index (`24 + 2*d_raw`). The pair occupies that register
/// plus `+1`.
#[inline]
pub(super) fn widearith_real_reg(ops: &[u64]) -> u8 {
    24 + 2 * (ops[0] as u8)
}

pub(super) fn avr_setup_widearith_inner(state: &mut AvrTestState, ops: &[u64], base: u16) {
    let d_raw = ops[0] as u16 & 0x3;
    let k = ops[1] as u16 & 0x3F;
    let init_pair = ops[2] as u16;

    let word: u16 = base
        | ((k & 0x30) << 2)  // K[5:4] → bits[7:6]
        | (d_raw << 4)       // d_raw → bits[5:4]
        | (k & 0x0F); // K[3:0] → bits[3:0]
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;
    let real_d = 24 + 2 * d_raw as u8;
    state.cpu.set_reg_pair(real_d, init_pair);
}

/// Const-generic setup for ADIW/SBIW (`BASE` = 0x9600 or 0x9700).
pub(super) fn setup_avr_widearith<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_widearith_inner(state, ops, BASE);
}

macro_rules! avr_widearith_spec {
    ($name:ident, $display:expr, $base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base as u32,
                width: 2,
                operand_fields: AVR_WIDEARITH_FIELDS,
            },
            operands: AVR_WIDEARITH_OPERANDS,
            setup: setup_avr_widearith::<$base>,
            execute: avr_execute_rd_rr,
            properties: $properties,
        };
    };
}
pub(super) use avr_widearith_spec;

// ---------------------------------------------------------------------------
// Conditional branch family (BRBS / BRBC) — encoding `1111 0Bkk kkkk ksss`
// ---------------------------------------------------------------------------
//
// Two specs (BRBS=0xF000, BRBC=0xF400) sharing a 3-bit SREG bit
// selector `s ∈ 0..7` and a 7-bit signed offset `k ∈ -64..63`. The
// numeric mnemonic aliases (BREQ = BRBS s=1, BRNE = BRBC s=1, BRCS =
// BRBS s=0, ...) are sugar over the same bit pattern; the runner
// sweeps every `s` and `k` value, so the alias forms are implicitly
// covered without separate specs.
//
// Operand convention:
//   ops[0] = s        (encoded, 0..7)
//   ops[1] = k_raw    (encoded, 0..127; sign-extended to -64..63 by [`brb_signed_k`])
//   ops[2] = init_sreg (env, 0..0xFF — seeds every SREG bit polarity)
//
// PC is word-addressed; the executor adds the signed k (in word units)
// to the pre-execute-incremented PC. With `pre.pc = 0` set in setup,
// negative offsets produce u32-wrapped post.pc values; the property
// helper [`brb_expected_pc`] mirrors the executor's
// `(pc as i32 + k as i32) as u32` cast exactly.

/// Encoded fields for BRBS/BRBC: `s` at bits[2:0] (3 bits), `k` at
/// bits[9:3] (7 bits, signed 2's complement).
pub(super) const AVR_BRB_FIELDS: &[OperandField] = &[
    OperandField {
        name: "s",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "k",
        bits: &[BitRange { lsb: 3, width: 7 }],
    },
];

pub(super) const AVR_BRB_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "s",
        kind: OperandKind::Immediate { min: 0, max: 7 },
    },
    OperandDef {
        name: "k",
        kind: OperandKind::Immediate { min: 0, max: 0x7F },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

/// Sign-extend the 7-bit branch offset operand to `i32` (the form the
/// executor uses internally).
#[inline]
pub(super) fn brb_signed_k(ops: &[u64]) -> i32 {
    let k = ops[1] as i32;
    if k & 0x40 != 0 { k | !0x7F } else { k }
}

/// Compute the expected post-execute PC (word units) for BRBS/BRBC
/// given the taken predicate's truth value. Mirrors the executor's
/// `(cpu.pc as i32 + k as i32) as u32` cast for the taken branch and
/// the bare `pc + 1` advance otherwise.
#[inline]
pub(super) fn brb_expected_pc(pre: &AvrTestState, ops: &[u64], taken: bool) -> u32 {
    let advance = 1 + if taken { brb_signed_k(ops) } else { 0 };
    (pre.cpu.pc as i32).wrapping_add(advance) as u32
}

pub(super) fn avr_setup_brb_inner(state: &mut AvrTestState, ops: &[u64], base: u16) {
    let s = ops[0] as u16 & 0x07;
    let k = ops[1] as u16 & 0x7F;
    let init_sreg = ops[2] as u8;

    let word: u16 = base | (k << 3) | s;
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.sreg = init_sreg;
}

pub(super) fn setup_avr_brb<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_brb_inner(state, ops, BASE);
}

macro_rules! avr_brb_spec {
    ($name:ident, $display:expr, $base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base as u32,
                width: 2,
                operand_fields: AVR_BRB_FIELDS,
            },
            operands: AVR_BRB_OPERANDS,
            setup: setup_avr_brb::<$base>,
            execute: avr_execute_rd_rr,
            properties: $properties,
        };
    };
}
pub(super) use avr_brb_spec;

// ---------------------------------------------------------------------------
// Pointer load/store family — encoding `1001 00xd dddd hhhh` (LD/ST X/Y/Z)
// ---------------------------------------------------------------------------
//
// LD Rd, X / X+ / -X / Y+ / -Y / Z+ / -Z
// ST X / X+ / -X / Y+ / -Y / Z+ / -Z, Rr
//
// (The displacement-bearing forms LDD/STD with q != 0 use a different
// encoding family and are handled separately.)
//
// Unlike all earlier AVR specs in this crate, pointer ops touch the
// data bus, so the test fixture needs:
//
//   1. A pre-loaded SRAM window the executor can read from. The setup
//      helper writes the test pattern into [`AvrTestState::sram_window`]
//      and the pointer-aware execute adapter copies it into the bus
//      *before* calling `execute()`.
//   2. A way to observe SRAM after execute. The adapter reads the
//      window back post-execute so properties can compare it against
//      the expected store value.
//
// [`avr_execute_pointer`] does both. It otherwise mirrors
// [`avr_execute_rd_rr`]: fetch + decode + advance PC + execute +
// register write-back.
//
// # Aliasing constraint
//
// We bound the encoded register operand to `0..=25`, excluding R26/R27
// (X), R28/R29 (Y), and R30/R31 (Z). For the X-pointer family this
// keeps the destination/source register disjoint from the X register
// so `LD R26, X+` (which writes R26 *and* increments X, the executor
// applying the increment last) doesn't need its own special-case
// property logic. Aliased forms are valid AVR but tested separately.

/// Pointer-aware execute adapter. Identical to [`avr_execute_rd_rr`]
/// except for SRAM window pre-load (before execute) and read-back
/// (after execute). Uses [`AvrTestState::sram_window`] as the source
/// of truth for the SRAM contents the spec wants to test against.
pub(super) fn avr_execute_pointer(state: &mut AvrTestState, _mock_bus: &mut MockBus) {
    let pc = state.cpu.pc as usize;
    let word1 = u16::from_le_bytes([state.flash[pc * 2], state.flash[pc * 2 + 1]]);
    let word2 = if pc * 2 + 3 < state.flash.len() {
        u16::from_le_bytes([state.flash[pc * 2 + 2], state.flash[pc * 2 + 3]])
    } else {
        0
    };

    let Decoded { insn, words } = decode(word1, word2);
    state.cpu.pc += words as u32;

    let mut avr_bus = Atmega328pBus::new();
    avr_bus.reg_shadow = state.cpu.r;
    avr_bus.clear_dirty();

    // Pre-load SRAM window into the bus.
    let base = state.sram_window_base as u32;
    for (i, &b) in state.sram_window.iter().enumerate() {
        avr_bus
            .write8(&AvrBusCtx, base + i as u32, b)
            .expect("SRAM pre-load should succeed");
    }

    execute(&mut state.cpu, &mut avr_bus, &AvrBusCtx, &state.flash, insn)
        .expect("execute should succeed on well-formed AVR pointer instruction");

    for i in 0..32 {
        if avr_bus.reg_dirty[i] {
            state.cpu.r[i] = avr_bus.reg_shadow[i];
        }
    }

    // Mirror SRAM back so post-state observations see the executor's writes.
    for (i, slot) in state.sram_window.iter_mut().enumerate() {
        *slot = avr_bus
            .read8(&AvrBusCtx, base + i as u32)
            .expect("SRAM read-back should succeed");
    }
}

/// Encoded fields for LD/ST pointer specs: just `d` (or `r`) at
/// bits[8:4], width 5. The low 4 bits of the encoded word identify
/// the variant (e.g., 0xC = X, 0xD = X+, 0xE = -X) and are baked into
/// the spec's `base`.
pub(super) const AVR_PTR_FIELDS: &[OperandField] = &[OperandField {
    name: "d",
    bits: &[BitRange { lsb: 4, width: 5 }],
}];

/// Operand layout for LD/ST X/Y/Z specs:
///   `[d, init_ptr_offset, init_mem_seed, init_Rd]`
/// - `d`: encoded register, capped at 25 to avoid pointer-register aliasing.
/// - `init_ptr_offset`: 0..62, sets pre.PTR = sram_window_base + offset + 1
///   (the +1 leaves room for the pre-decrement variant to land in window).
/// - `init_mem_seed`: 0..0xFF, seeds a deterministic SRAM pattern.
/// - `init_Rd`: 0..0xFF, initial value of `Rd` (LD overwrites; ST uses as source).
pub(super) const AVR_PTR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d",
        kind: OperandKind::Register { max: 25 },
    },
    OperandDef {
        name: "init_ptr_offset",
        kind: OperandKind::Immediate { min: 0, max: 62 },
    },
    OperandDef {
        name: "init_mem_seed",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

/// Resolve the pre-state pointer value: `sram_window_base + offset + 1`.
/// The +1 ensures pre-decrement variants find the addressed byte
/// inside the window.
#[inline]
pub(super) fn ptr_pre_value(state: &AvrTestState, ops: &[u64]) -> u16 {
    state.sram_window_base + ops[1] as u16 + 1
}

/// Seed `state.sram_window` with a deterministic pattern derived from
/// `init_mem_seed`. Each byte is `(seed + index) mod 256`, giving each
/// position a distinct value so a property failure points to a specific
/// addressing bug rather than a value mix-up.
pub(super) fn seed_sram_window(state: &mut AvrTestState, ops: &[u64]) {
    let seed = ops[2] as u8;
    for (i, slot) in state.sram_window.iter_mut().enumerate() {
        *slot = seed.wrapping_add(i as u8);
    }
}

/// Common LD/ST X/Y/Z setup. Writes the encoded word to flash, seeds
/// `r[d]` and the SRAM window, and sets the pointer register pair via
/// the supplied `set_ptr` callback (which encapsulates which of X/Y/Z
/// to target). The `base` is the encoding base (e.g. 0x900C for LD X).
pub(super) fn avr_setup_ptr_inner(
    state: &mut AvrTestState,
    ops: &[u64],
    base: u16,
    set_ptr: fn(&mut AvrCpuState, u16),
) {
    let d = ops[0] as u8;
    let init_rd = ops[3] as u8;

    let word: u16 = base | ((d as u16 & 0x1F) << 4);
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;

    seed_sram_window(state, ops);
    state.cpu.r[d as usize] = init_rd;

    let ptr_value = ptr_pre_value(state, ops);
    set_ptr(&mut state.cpu, ptr_value);
}

// X / Y / Z pointer setups. Each uses [`avr_setup_ptr_inner`] with the
// matching `set_<x|y|z>_reg` callback. Operand bound (`max: 25`) on the
// encoded register field excludes every pointer-pair (R26/R27,
// R28/R29, R30/R31), so a single `AVR_PTR_OPERANDS` definition is
// shared across all three families.

pub(super) fn setup_avr_ld_x<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_ptr_inner(state, ops, BASE, AvrCpuState::set_x_reg);
}

pub(super) fn setup_avr_ld_y<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_ptr_inner(state, ops, BASE, AvrCpuState::set_y_reg);
}

pub(super) fn setup_avr_ld_z<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_ptr_inner(state, ops, BASE, AvrCpuState::set_z_reg);
}

macro_rules! avr_ld_x_spec {
    ($name:ident, $display:expr, $base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base as u32,
                width: 2,
                operand_fields: AVR_PTR_FIELDS,
            },
            operands: AVR_PTR_OPERANDS,
            setup: setup_avr_ld_x::<$base>,
            execute: avr_execute_pointer,
            properties: $properties,
        };
    };
}
pub(super) use avr_ld_x_spec;

macro_rules! avr_ld_y_spec {
    ($name:ident, $display:expr, $base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base as u32,
                width: 2,
                operand_fields: AVR_PTR_FIELDS,
            },
            operands: AVR_PTR_OPERANDS,
            setup: setup_avr_ld_y::<$base>,
            execute: avr_execute_pointer,
            properties: $properties,
        };
    };
}
pub(super) use avr_ld_y_spec;

macro_rules! avr_ld_z_spec {
    ($name:ident, $display:expr, $base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base as u32,
                width: 2,
                operand_fields: AVR_PTR_FIELDS,
            },
            operands: AVR_PTR_OPERANDS,
            setup: setup_avr_ld_z::<$base>,
            execute: avr_execute_pointer,
            properties: $properties,
        };
    };
}
pub(super) use avr_ld_z_spec;

// ---------------------------------------------------------------------------
// LDD / STD with displacement (Y/Z + q)
// ---------------------------------------------------------------------------
//
// Encoding `10q0 qq0d dddd Yqqq` (load) / `10q0 qq1d dddd Yqqq` (store)
// where Y bit selects Y=1 / Z=0 and `q` is a 6-bit unsigned displacement
// split into three encoding fields:
//   q[5]   at bit 13
//   q[4:3] at bits 11:10
//   q[2:0] at bits 2:0
//
// q=0 forms also subsume the basic `LD Rd, Y` / `LD Rd, Z` /
// `ST Y, Rr` / `ST Z, Rr` mnemonics that the inc/dec encoding family
// (Steps 35/36) doesn't cover.
//
// addr_used = pre.PTR + q. With ptr_offset ∈ 0..=63 and q ∈ 0..=63,
// max addr offset is 126, fitting the 128-byte sram_window bumped for
// this step.

/// Encoded fields for LDD/STD: `d` at bits[8:4] (5 bits) and the
/// 3-piece-split `q` displacement.
pub(super) const AVR_LDD_FIELDS: &[OperandField] = &[
    OperandField {
        name: "d",
        bits: &[BitRange { lsb: 4, width: 5 }],
    },
    OperandField {
        name: "q",
        bits: &[
            BitRange { lsb: 13, width: 1 }, // q[5]
            BitRange { lsb: 10, width: 2 }, // q[4:3]
            BitRange { lsb: 0, width: 3 },  // q[2:0]
        ],
    },
];

/// Operand layout `[d, q, init_ptr_offset, init_mem_seed, init_Rd]`.
/// `d` is bound to 0..=25 (consistent with the inc/dec families,
/// avoiding aliasing with any pointer pair).
pub(super) const AVR_LDD_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d",
        kind: OperandKind::Register { max: 25 },
    },
    OperandDef {
        name: "q",
        kind: OperandKind::Immediate { min: 0, max: 0x3F },
    },
    OperandDef {
        name: "init_ptr_offset",
        kind: OperandKind::Immediate { min: 0, max: 63 },
    },
    OperandDef {
        name: "init_mem_seed",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

/// Helper for properties: returns the displacement operand `q`.
#[inline]
pub(super) fn ldd_q(ops: &[u64]) -> u16 {
    ops[1] as u16
}

pub(super) fn avr_setup_ldd_inner(
    state: &mut AvrTestState,
    ops: &[u64],
    base: u16,
    set_ptr: fn(&mut AvrCpuState, u16),
) {
    let d = ops[0] as u16 & 0x1F;
    let q = ops[1] as u16 & 0x3F;
    let ptr_offset = ops[2] as u16;
    let init_mem = ops[3] as u8;
    let init_rd = ops[4] as u8;

    let word: u16 = base
        | (d << 4)
        | ((q & 0x20) << 8)  // q[5]   → bit 13
        | ((q & 0x18) << 7)  // q[4:3] → bits 11:10
        | (q & 0x07); // q[2:0] → bits 2:0
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.r[d as usize] = init_rd;

    // Seed the SRAM window with a deterministic per-byte pattern.
    for (i, slot) in state.sram_window.iter_mut().enumerate() {
        *slot = init_mem.wrapping_add(i as u8);
    }

    set_ptr(&mut state.cpu, state.sram_window_base + ptr_offset);
}

pub(super) fn setup_avr_ldd_y<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_ldd_inner(state, ops, BASE, AvrCpuState::set_y_reg);
}

pub(super) fn setup_avr_ldd_z<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_ldd_inner(state, ops, BASE, AvrCpuState::set_z_reg);
}

macro_rules! avr_ldd_y_spec {
    ($name:ident, $display:expr, $base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base as u32,
                width: 2,
                operand_fields: AVR_LDD_FIELDS,
            },
            operands: AVR_LDD_OPERANDS,
            setup: setup_avr_ldd_y::<$base>,
            execute: avr_execute_pointer,
            properties: $properties,
        };
    };
}
pub(super) use avr_ldd_y_spec;

macro_rules! avr_ldd_z_spec {
    ($name:ident, $display:expr, $base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base as u32,
                width: 2,
                operand_fields: AVR_LDD_FIELDS,
            },
            operands: AVR_LDD_OPERANDS,
            setup: setup_avr_ldd_z::<$base>,
            execute: avr_execute_pointer,
            properties: $properties,
        };
    };
}
pub(super) use avr_ldd_z_spec;

// ---------------------------------------------------------------------------
// LDS / STS — 32-bit absolute-address load/store
// ---------------------------------------------------------------------------
//
// First *2-word* AVR instructions in this crate. Encoding:
//   LDS Rd, k:  word1 = 0x9000 | (d << 4),  word2 = k    (16-bit address)
//   STS k, Rr:  word1 = 0x9200 | (r << 4),  word2 = k
//
// `k` is a full 16-bit data-address (hard-bounded to the
// `sram_window` range here, ATmega328P SRAM = 0x0100..0x08FF).
//
// # u32-encoding convention (matches RP2040 Thumb-32)
//
// `Encoding.base: u32` packs both halves: `(word2 << 16) | word1`. Bit
// positions in `OperandField.bits` use u32 indexing — bits[15:0] are
// word1, bits[31:16] are word2. The setup helper below hand-emits the
// 4-byte little-endian sequence into `state.flash[0..4]` so the AVR
// Harvard execute path can fetch both halves uniformly.
//
// `width: 4` is what tells the runner this is a 2-word instruction.

/// Encoded fields for LDS/STS:
/// - `d` (or `r`) at bits[8:4] of word1 (= u32 bits[8:4])
/// - `k` at bits[15:0] of word2 (= u32 bits[31:16])
pub(super) const AVR_LDS_FIELDS: &[OperandField] = &[
    OperandField {
        name: "d",
        bits: &[BitRange { lsb: 4, width: 5 }],
    },
    OperandField {
        name: "k",
        bits: &[BitRange { lsb: 16, width: 16 }],
    },
];

/// Operand layout for LDS/STS: `[d, k, init_mem_seed, init_Rd]`. `k` is
/// constrained to `[sram_window_base, sram_window_base+127]` so the
/// addressed byte always falls in the seeded SRAM window. `d` (or `r`)
/// uses the full 0..31 register range — no pointer aliasing constraint
/// applies because LDS/STS uses an immediate address rather than a
/// pointer-pair register.
pub(super) const AVR_LDS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d",
        kind: OperandKind::Register { max: 31 },
    },
    OperandDef {
        name: "k",
        kind: OperandKind::Immediate {
            min: 0x0100,
            max: 0x017F,
        },
    },
    OperandDef {
        name: "init_mem_seed",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

pub(super) fn avr_setup_lds_inner(state: &mut AvrTestState, ops: &[u64], word1_base: u16) {
    let d = ops[0] as u16 & 0x1F;
    let k = ops[1] as u16;
    let init_mem = ops[2] as u8;
    let init_rd = ops[3] as u8;

    let word1: u16 = word1_base | (d << 4);
    let word2: u16 = k;
    state.flash[0..2].copy_from_slice(&word1.to_le_bytes());
    state.flash[2..4].copy_from_slice(&word2.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.r[d as usize] = init_rd;

    for (i, slot) in state.sram_window.iter_mut().enumerate() {
        *slot = init_mem.wrapping_add(i as u8);
    }
}

pub(super) fn setup_avr_lds<const WORD1_BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_lds_inner(state, ops, WORD1_BASE);
}

macro_rules! avr_lds_spec {
    ($name:ident, $display:expr, $word1_base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            // u32 base packs word2 (high) over word1 (low). word2 is
            // the addr operand, so its base contribution is 0.
            encoding: Encoding {
                base: $word1_base as u32,
                width: 4,
                operand_fields: AVR_LDS_FIELDS,
            },
            operands: AVR_LDS_OPERANDS,
            setup: setup_avr_lds::<$word1_base>,
            execute: avr_execute_pointer,
            properties: $properties,
        };
    };
}
pub(super) use avr_lds_spec;

// ---------------------------------------------------------------------------
// PUSH / POP — stack manipulation with SP auto-update
// ---------------------------------------------------------------------------
//
// PUSH Rr  (0x920F | r<<4):  MEM[SP] ← Rr; SP ← SP − 1
// POP  Rd  (0x900F | d<<4):  SP ← SP + 1; Rd ← MEM[SP]
//
// First specs to mutate SP. The shared
// [`prop_avr_skip_sp_unchanged`] property therefore *cannot* be reused
// — these specs verify SP changed by exactly ±1. Reuses the
// `sram_window` fixture and pointer-aware execute adapter.

/// Operand layout for PUSH/POP: `[reg, sp_offset, init_mem_seed, init_Rd]`.
/// `reg` is full 0..=31 — no pointer aliasing (PUSH/POP don't use the
/// pointer pairs for addressing). `sp_offset` ∈ 0..=126 places pre.SP
/// inside the sram_window such that:
///   - PUSH writes at pre.SP = base + sp_offset (in window).
///   - POP reads at pre.SP + 1 = base + sp_offset + 1 (≤ base + 127, in window).
pub(super) const AVR_STACK_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d",
        kind: OperandKind::Register { max: 31 },
    },
    OperandDef {
        name: "sp_offset",
        kind: OperandKind::Immediate { min: 0, max: 126 },
    },
    OperandDef {
        name: "init_mem_seed",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

pub(super) fn avr_setup_stack_inner(state: &mut AvrTestState, ops: &[u64], base: u16) {
    let reg = ops[0] as u16 & 0x1F;
    let sp_offset = ops[1] as u16;
    let init_mem = ops[2] as u8;
    let init_reg = ops[3] as u8;

    let word: u16 = base | (reg << 4);
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.r[reg as usize] = init_reg;
    state.cpu.sp = state.sram_window_base + sp_offset;

    for (i, slot) in state.sram_window.iter_mut().enumerate() {
        *slot = init_mem.wrapping_add(i as u8);
    }
}

pub(super) fn setup_avr_stack<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    avr_setup_stack_inner(state, ops, BASE);
}

macro_rules! avr_stack_spec {
    ($name:ident, $display:expr, $base:literal, $properties:ident) => {
        pub const $name: InstructionSpec<AvrTestState> = InstructionSpec {
            name: $display,
            encoding: Encoding {
                base: $base as u32,
                width: 2,
                operand_fields: AVR_PTR_FIELDS,
            },
            operands: AVR_STACK_OPERANDS,
            setup: setup_avr_stack::<$base>,
            execute: avr_execute_pointer,
            properties: $properties,
        };
    };
}
pub(super) use avr_stack_spec;

// ---------------------------------------------------------------------------
// Relative branch / call (RJMP / RCALL) — encoding `110X kkkk kkkk kkkk`
// ---------------------------------------------------------------------------
//
// RJMP k   (0xC000 | k):  PC ← PC + 1 + signed(k)
// RCALL k  (0xD000 | k):  push (PC+1) high then low; SP -= 2;
//                          PC ← PC + 1 + signed(k)
//
// `k` is a 12-bit signed PC-relative offset (-2048..+2047 in word
// units). The runner samples the encoded form (0..=0xFFF); the helper
// [`rel12_signed_k`] sign-extends to i32 for property formulas.
//
// # Coverage limitation
//
// Setup pins `pre.PC = 0` in `state.cpu.pc`, so the pushed return
// address (RCALL) is always 0x0001 — high byte = 0, low byte = 1.
// This exercises the byte-split formula correctly (a swapped split
// would push (1, 0) and fail the property), but does not vary the
// pushed bytes across iterations. Wider PC coverage would require
// enlarging `state.flash` (currently 16 bytes) so multiple PC
// positions can host the instruction word.

pub(super) const AVR_REL_FIELDS: &[OperandField] = &[OperandField {
    name: "k",
    bits: &[BitRange { lsb: 0, width: 12 }],
}];

pub(super) const AVR_RJMP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "k",
        kind: OperandKind::Immediate { min: 0, max: 0xFFF },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

pub(super) const AVR_RCALL_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "k",
        kind: OperandKind::Immediate { min: 0, max: 0xFFF },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "sp_offset",
        kind: OperandKind::Immediate { min: 0, max: 126 },
    },
    OperandDef {
        name: "init_mem_seed",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

/// Sign-extend the 12-bit branch offset operand to i32.
#[inline]
pub(super) fn rel12_signed_k(ops: &[u64]) -> i32 {
    let k = ops[0] as i32 & 0xFFF;
    if k & 0x800 != 0 { k | !0xFFF } else { k }
}

pub(super) fn setup_avr_rjmp(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    let k = ops[0] as u16 & 0xFFF;
    let init_sreg = ops[1] as u8;

    let word: u16 = 0xC000 | k;
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.sreg = init_sreg;
}

pub(super) fn setup_avr_rcall(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    let k = ops[0] as u16 & 0xFFF;
    let init_sreg = ops[1] as u8;
    let sp_offset = ops[2] as u16;
    let init_mem = ops[3] as u8;

    let word: u16 = 0xD000 | k;
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.sreg = init_sreg;
    // pre.SP = base + sp_offset + 1 keeps both pushed bytes
    // (at pre.SP and pre.SP - 1) inside the 128-byte sram_window.
    state.cpu.sp = state.sram_window_base + sp_offset + 1;

    for (i, slot) in state.sram_window.iter_mut().enumerate() {
        *slot = init_mem.wrapping_add(i as u8);
    }
}

// ---------------------------------------------------------------------------
// No-operand control-flow primitives (RET / RETI / IJMP / ICALL)
// ---------------------------------------------------------------------------
//
// Four 16-bit instructions with no encoded operands — the entire word
// is the opcode:
//
// | Mnemonic | Word   | Operation                                          |
// |----------|--------|----------------------------------------------------|
// | RET      | 0x9508 | SP += 1; lo = MEM[SP]; SP += 1; hi = MEM[SP];      |
// |          |        | PC = (hi << 8) | lo                                |
// | RETI     | 0x9518 | as RET; SREG.I ← 1                                 |
// | IJMP     | 0x9409 | PC ← Z (Z = R31:R30)                               |
// | ICALL    | 0x9509 | push (PC + 1) high then low; SP -= 2; PC ← Z       |
//
// RET/RETI read 2 bytes from the stack; the addressed bytes
// (pre.SP + 1 and pre.SP + 2) must land inside the 128-byte
// sram_window. Setup pins pre.SP accordingly.
//
// IJMP/ICALL use Z (R31:R30) as the jump target; the env operand
// `init_z` seeds it. ICALL additionally pushes the return PC, like
// RCALL — same `pre.PC = 0` coverage limitation applies.

pub(super) const AVR_RET_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "sp_offset",
        kind: OperandKind::Immediate { min: 0, max: 125 },
    },
    OperandDef {
        name: "init_mem_seed",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

pub(super) const AVR_IJMP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "init_z",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

pub(super) const AVR_ICALL_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "init_z",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "sp_offset",
        kind: OperandKind::Immediate { min: 0, max: 126 },
    },
    OperandDef {
        name: "init_mem_seed",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

/// Seed all 32 GPRs with a deterministic non-zero pattern derived
/// from `salt`. Used by setups whose specs assert "all GPRs
/// unchanged" — without this, a regression that zeroes the register
/// file would still satisfy `pre.r == post.r` because both default
/// to zero.
///
/// `derive_avr_reg_byte` alone is not sufficient: for some
/// `(salt, idx)` pairs (notably `salt == 0, idx == 0`) it returns 0,
/// leaving a vacuous-check hole. Each seeded byte therefore has bit
/// `idx & 7` forced on so it is guaranteed non-zero at every index.
pub(super) fn seed_all_gprs(state: &mut AvrTestState, salt: u32) {
    for i in 0u8..32 {
        let byte = derive_avr_reg_byte(salt, i) | (1u8 << (i & 7));
        state.cpu.r[i as usize] = byte;
    }
}

/// Const-generic setup for RET / RETI. `WORD` is the full 16-bit
/// instruction word. Pre.SP is placed so MEM[pre.SP + 1] and
/// MEM[pre.SP + 2] (the popped low/high return bytes) are inside the
/// sram_window.
pub(super) fn setup_avr_ret_word<const WORD: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    let sp_offset = ops[0] as u16;
    let init_mem = ops[1] as u8;
    let init_sreg = ops[2] as u8;

    state.flash[0..2].copy_from_slice(&WORD.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.sreg = init_sreg;
    state.cpu.sp = state.sram_window_base + sp_offset;

    seed_all_gprs(state, (init_mem as u32) ^ ((sp_offset as u32) << 8));

    for (i, slot) in state.sram_window.iter_mut().enumerate() {
        *slot = init_mem.wrapping_add(i as u8);
    }
}

pub(super) fn setup_avr_ijmp(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    let init_z = ops[0] as u16;
    let init_sreg = ops[1] as u8;

    state.flash[0..2].copy_from_slice(&0x9409_u16.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.sreg = init_sreg;

    // Seed GPRs first; set_z_reg below overwrites R30/R31.
    seed_all_gprs(state, (init_z as u32) ^ ((init_sreg as u32) << 16));
    state.cpu.set_z_reg(init_z);

    // Set SP to a non-default value so "SP unchanged" isn't vacuous.
    // 0x0200 is just outside the sram_window (which IJMP doesn't
    // touch); XOR with init_sreg/init_z gives variation across cases.
    state.cpu.sp = 0x0200 ^ init_z ^ ((init_sreg as u16) << 8);
}

pub(super) fn setup_avr_icall(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    let init_z = ops[0] as u16;
    let init_sreg = ops[1] as u8;
    let sp_offset = ops[2] as u16;
    let init_mem = ops[3] as u8;

    state.flash[0..2].copy_from_slice(&0x9509_u16.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.sreg = init_sreg;

    seed_all_gprs(state, (init_z as u32) ^ ((init_mem as u32) << 16));
    state.cpu.set_z_reg(init_z);
    state.cpu.sp = state.sram_window_base + sp_offset + 1;

    for (i, slot) in state.sram_window.iter_mut().enumerate() {
        *slot = init_mem.wrapping_add(i as u8);
    }
}

// ---------------------------------------------------------------------------
// CALL / JMP — 22-bit absolute address (2-word)
// ---------------------------------------------------------------------------
//
// Encoding `1001 010k_kkkk_11Xk  kkkk_kkkk_kkkk_kkkk` where X selects
// JMP(0) / CALL(1):
//   word1[8:4] = k[21:17]     (high 5 bits of address)
//   word1[0]   = k[16]
//   word2      = k[15:0]      (low 16 bits)
//
// Same u32 packing as LDS/STS: `(word2 << 16) | word1`.
//
// JMP k     (word1 = 0x940C):  PC ← k
// CALL k    (word1 = 0x940E):  push (PC + 2) high then low; SP -= 2; PC ← k
//   (PC + 2 because CALL is 2 words, and the executor pre-advances PC.)

/// Encoded fields for CALL/JMP. The 22-bit `k` is split into three
/// pieces; runner MSB-first assembly delivers k[21:17] → first slice,
/// k[16] → second slice, k[15:0] → third slice.
pub(super) const AVR_CALL_FIELDS: &[OperandField] = &[OperandField {
    name: "k",
    bits: &[
        BitRange { lsb: 4, width: 5 },   // k[21:17] in word1[8:4]
        BitRange { lsb: 0, width: 1 },   // k[16]    in word1[0]
        BitRange { lsb: 16, width: 16 }, // k[15:0]  in word2
    ],
}];

pub(super) const AVR_JMP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "k",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0x3F_FFFF,
        },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

pub(super) const AVR_CALL_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "k",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0x3F_FFFF,
        },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "sp_offset",
        kind: OperandKind::Immediate { min: 0, max: 126 },
    },
    OperandDef {
        name: "init_mem_seed",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

/// Hand-emit the 4-byte CALL/JMP encoding into `state.flash[0..4]`.
/// Mirrors the runner's MSB-first assembly so the AVR Harvard fetch
/// path sees the same bytes the runner thinks it wrote to MockBus.
fn write_call_jmp_word(state: &mut AvrTestState, k: u32, word1_base: u16) {
    let k = k & 0x3F_FFFF;
    let word1: u16 = word1_base | (((k >> 17) & 0x1F) << 4) as u16 | ((k >> 16) & 1) as u16;
    let word2: u16 = (k & 0xFFFF) as u16;
    state.flash[0..2].copy_from_slice(&word1.to_le_bytes());
    state.flash[2..4].copy_from_slice(&word2.to_le_bytes());
}

pub(super) fn setup_avr_jmp(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    let k = ops[0] as u32;
    let init_sreg = ops[1] as u8;

    write_call_jmp_word(state, k, 0x940C);
    state.cpu.pc = 0;
    state.cpu.sreg = init_sreg;

    seed_all_gprs(state, k ^ ((init_sreg as u32) << 16));
    // SP at a non-default value so "SP unchanged" isn't vacuous.
    state.cpu.sp = 0x0200 ^ ((k & 0xFFFF) as u16) ^ ((init_sreg as u16) << 8);
}

pub(super) fn setup_avr_call(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    let k = ops[0] as u32;
    let init_sreg = ops[1] as u8;
    let sp_offset = ops[2] as u16;
    let init_mem = ops[3] as u8;

    write_call_jmp_word(state, k, 0x940E);
    state.cpu.pc = 0;
    state.cpu.sreg = init_sreg;

    seed_all_gprs(state, k ^ ((init_mem as u32) << 16));
    state.cpu.sp = state.sram_window_base + sp_offset + 1;

    for (i, slot) in state.sram_window.iter_mut().enumerate() {
        *slot = init_mem.wrapping_add(i as u8);
    }
}

// ---------------------------------------------------------------------------
// MOVW Rd+1:Rd, Rr+1:Rr — 16-bit register-pair copy
// ---------------------------------------------------------------------------
//
// Encoding: `0000 0001 dddd rrrr` (0x0100). Both `d` and `r` are 4-bit
// encoded register indices; the actual register pairs are even-aligned:
// `actual = 2 * encoded`.
//
// `cpu.r[2*d]   <- cpu.r[2*r]`
// `cpu.r[2*d+1] <- cpu.r[2*r+1]`

pub(super) const AVR_MOVW_FIELDS: &[OperandField] = &[
    OperandField {
        name: "d_raw",
        bits: &[BitRange { lsb: 4, width: 4 }],
    },
    OperandField {
        name: "r_raw",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
];

/// Operand layout: `[d_raw, r_raw, init_dst, init_src]`. Both d_raw and
/// r_raw are encoded; the trailing two are env (16-bit pair values).
pub(super) const AVR_MOVW_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d_raw",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
    OperandDef {
        name: "r_raw",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
    OperandDef {
        name: "init_dst",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
    OperandDef {
        name: "init_src",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
];

#[inline]
pub(super) fn movw_dst_reg(ops: &[u64]) -> u8 {
    (ops[0] as u8) * 2
}

#[inline]
pub(super) fn movw_src_reg(ops: &[u64]) -> u8 {
    (ops[1] as u8) * 2
}

pub(super) fn setup_avr_movw(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    let d_raw = ops[0] as u8 & 0xF;
    let r_raw = ops[1] as u8 & 0xF;
    let init_dst = ops[2] as u16;
    let init_src = ops[3] as u16;

    let word: u16 = 0x0100 | ((d_raw as u16) << 4) | (r_raw as u16);
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;

    // Seed all 32 GPRs with non-zero pattern so unaliased pair tests
    // can verify "other regs unchanged" non-vacuously.
    seed_all_gprs(state, init_src as u32 ^ ((init_dst as u32) << 16));

    // Then plant the dst pair, then the src pair. With d_raw == r_raw
    // (aliasing), init_src lands last and "wins" — the property's
    // pre.r[2*r..] read therefore observes init_src on both sides,
    // and the post-state copy is a self-copy (no observable change).
    let actual_d = (d_raw as usize) * 2;
    let actual_r = (r_raw as usize) * 2;
    state.cpu.set_reg_pair(actual_d as u8, init_dst);
    state.cpu.set_reg_pair(actual_r as u8, init_src);
}

// ---------------------------------------------------------------------------
// BSET / BCLR — SREG single-bit set/clear
// ---------------------------------------------------------------------------
//
// BSET s:  0x9408 | (s << 4)   SREG[s] ← 1
// BCLR s:  0x9488 | (s << 4)   SREG[s] ← 0

pub(super) const AVR_BSET_FIELDS: &[OperandField] = &[OperandField {
    name: "s",
    bits: &[BitRange { lsb: 4, width: 3 }],
}];

pub(super) const AVR_BSET_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "s",
        kind: OperandKind::Immediate { min: 0, max: 7 },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

pub(super) fn avr_setup_bset_inner(state: &mut AvrTestState, ops: &[u64], base: u16) {
    let s = ops[0] as u16 & 0x7;
    let init_sreg = ops[1] as u8;

    let word: u16 = base | (s << 4);
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.sreg = init_sreg;
    seed_all_gprs(state, init_sreg as u32);
}

pub(super) fn setup_avr_bset(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_bset_inner(state, ops, 0x9408);
}

pub(super) fn setup_avr_bclr(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_bset_inner(state, ops, 0x9488);
}

// ---------------------------------------------------------------------------
// BLD / BST — bit copy between SREG.T and Rd[b]
// ---------------------------------------------------------------------------
//
// BLD Rd, b:  0xF800 | (d << 4) | b   Rd[b] ← SREG.T
// BST Rd, b:  0xFA00 | (d << 4) | b   SREG.T ← Rd[b]

pub(super) const AVR_BLD_BST_FIELDS: &[OperandField] = &[
    OperandField {
        name: "d",
        bits: &[BitRange { lsb: 4, width: 5 }],
    },
    OperandField {
        name: "b",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
];

pub(super) const AVR_BLD_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d",
        kind: OperandKind::Register { max: 31 },
    },
    OperandDef {
        name: "b",
        kind: OperandKind::Immediate { min: 0, max: 7 },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        // SREG seed: `init_sreg` covers all 8 polarities of T (and
        // verifies BLD doesn't perturb non-T flags).
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

pub(super) const AVR_BST_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d",
        kind: OperandKind::Register { max: 31 },
    },
    OperandDef {
        name: "b",
        kind: OperandKind::Immediate { min: 0, max: 7 },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

pub(super) fn avr_setup_bld_bst_inner(state: &mut AvrTestState, ops: &[u64], base: u16) {
    let d = ops[0] as u8 & 0x1F;
    let b = ops[1] as u16 & 0x7;
    let init_rd = ops[2] as u8;
    let init_sreg = ops[3] as u8;

    let word: u16 = base | ((d as u16) << 4) | b;
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.sreg = init_sreg;
    seed_all_gprs(state, (init_rd as u32) ^ ((init_sreg as u32) << 8));
    state.cpu.r[d as usize] = init_rd;
}

pub(super) fn setup_avr_bld(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_bld_bst_inner(state, ops, 0xF800);
}

pub(super) fn setup_avr_bst(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_bld_bst_inner(state, ops, 0xFA00);
}

// ---------------------------------------------------------------------------
// LPM — Load Program Memory (Harvard read of `state.flash`)
// ---------------------------------------------------------------------------
//
// Three forms:
//   LPM           (0x95C8)              R0 ← flash[Z]
//   LPM Rd, Z     (0x9004 | d<<4)       Rd ← flash[Z]
//   LPM Rd, Z+    (0x9005 | d<<4)       Rd ← flash[Z]; Z ← Z + 1
//
// Reads come from `state.flash`, NOT `state.sram_window` — these are
// the only specs in this crate that exercise the program-memory side
// of AVR's Harvard architecture. Setup writes the LPM instruction
// itself at flash[0..2] and seeds flash[2..16] with a deterministic
// pattern; `init_z ∈ 0..=15` keeps reads in-bounds.
//
// `d` is restricted to 0..=29 for the LPM Rd / LPM Rd, Z+ forms to
// avoid aliasing with R30/R31 (= Z's underlying register pair). Full
// 0..=31 LPM Rd is valid AVR but the inc form's "post.Z = pre.Z + 1"
// vs "post.r[d] = flash[pre.Z]" interaction with d ∈ {30, 31} is
// deferred.

pub(super) const AVR_LPM_NOARG_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "init_z",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
    OperandDef {
        name: "init_flash_seed",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

/// Operand layout for `LPM Rd, Z` (no inc). Full `d ∈ 0..=31` — there
/// is no Z writeback, so R30/R31 don't alias with anything.
pub(super) const AVR_LPMZ_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d",
        kind: OperandKind::Register { max: 31 },
    },
    OperandDef {
        name: "init_z",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
    OperandDef {
        name: "init_flash_seed",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

/// Operand layout for `LPM Rd, Z+` (post-increment). Restricted to
/// `d ∈ 0..=29` — when d = 30 or 31, the register write and the
/// `set_z_reg(addr + 1)` writeback race, requiring a different
/// post-state property formula. Deferred to a follow-up.
pub(super) const AVR_LPMZINC_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d",
        kind: OperandKind::Register { max: 29 },
    },
    OperandDef {
        name: "init_z",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
    OperandDef {
        name: "init_flash_seed",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

/// Encoded fields for the register-form LPM specs.
pub(super) const AVR_LPM_REG_FIELDS: &[OperandField] = &[OperandField {
    name: "d",
    bits: &[BitRange { lsb: 4, width: 5 }],
}];

/// Seed `state.flash[2..16]` with a deterministic pattern derived
/// from `seed`. `flash[0..2]` is reserved for the instruction word
/// itself, written by callers before this helper runs.
pub(super) fn seed_flash_data(state: &mut AvrTestState, seed: u8) {
    for i in 2..state.flash.len() {
        state.flash[i] = seed.wrapping_add((i - 2) as u8);
    }
}

pub(super) fn setup_avr_lpm_noarg(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    let init_z = ops[0] as u16;
    let init_flash_seed = ops[1] as u8;
    let init_sreg = ops[2] as u8;

    state.flash[0..2].copy_from_slice(&0x95C8_u16.to_le_bytes());
    seed_flash_data(state, init_flash_seed);
    state.cpu.pc = 0;
    state.cpu.sreg = init_sreg;
    seed_all_gprs(state, (init_z as u32) ^ ((init_sreg as u32) << 8));
    state.cpu.set_z_reg(init_z);
}

/// Const-generic setup for `LPM Rd, Z` and `LPM Rd, Z+`. `BASE` is the
/// 16-bit instruction-word base (0x9004 for LPMZ, 0x9005 for LPMZInc).
pub(super) fn setup_avr_lpm_reg<const BASE: u16>(
    state: &mut AvrTestState,
    _bus: &mut MockBus,
    ops: &[u64],
) {
    let d = ops[0] as u16 & 0x1F;
    let init_z = ops[1] as u16;
    let init_flash_seed = ops[2] as u8;
    let init_sreg = ops[3] as u8;

    let word: u16 = BASE | (d << 4);
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    seed_flash_data(state, init_flash_seed);
    state.cpu.pc = 0;
    state.cpu.sreg = init_sreg;
    seed_all_gprs(
        state,
        (init_z as u32) ^ ((init_sreg as u32) << 8) ^ ((d as u32) << 24),
    );
    // Set Z *after* GPR seeding so seeded R30/R31 don't override our Z.
    state.cpu.set_z_reg(init_z);
}

// ---------------------------------------------------------------------------
// IN / OUT — I/O port access (data-bus addresses 0x20..=0x5F)
// ---------------------------------------------------------------------------
//
// IN  Rd, A     (0xB000 base)   Rd ← MEM[0x20 + A]
// OUT A, Rr     (0xB800 base)   MEM[0x20 + A] ← Rr
//
// `A` is a 6-bit I/O port number split across two encoded slices:
// A[5:4] at bits[10:9] and A[3:0] at bits[3:0]. `d` (or `r`) at
// bits[8:4] is a full 0..=31 register.
//
// # Coverage / restriction
//
// The executor calls `bus.write8(0x20 + a, ...)` for OUT, and the
// `Atmega328pBus` write path intercepts writes to PINB / PINC / PIND
// (data 0x23 / 0x26 / 0x29 → A = 3 / 6 / 9) and routes them to a
// separate `pinx_written` array, so a normal `io_window` read-back
// would see the original value, not the written one. To keep the
// property simple, OUT is restricted to A ∈ 16..=63 (data
// 0x30..=0x5F) which avoids every PINx address. IN doesn't have this
// problem (read goes through `io_regs` even for PINx) so it sweeps
// the full A ∈ 0..=63 range.

/// Encoded fields for IN/OUT. A is split across two ranges per the
/// AVR encoding; the runner's MSB-first multi-range assembly gives
/// A[5:4] → first slice, A[3:0] → second.
pub(super) const AVR_IN_OUT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "d",
        bits: &[BitRange { lsb: 4, width: 5 }],
    },
    OperandField {
        name: "a",
        bits: &[
            BitRange { lsb: 9, width: 2 }, // A[5:4]
            BitRange { lsb: 0, width: 4 }, // A[3:0]
        ],
    },
];

// # SPL / SPH / SREG exclusion (A 61..63)
//
// `Atmega328pSystem::step_one` mirrors `cpu.sp` / `cpu.sreg` ↔
// `io_regs[0x3D..=0x3F]` around each instruction so that
// `IN Rd, SPL/SPH/SREG` returns the live CPU core values and
// `OUT SPL/SPH/SREG, Rr` updates them. Our spec adapter does *not*
// reproduce that mirror, and the IN/OUT properties (notably the
// `SP unchanged` / `all SREG bits unchanged` invariants for OUT)
// would disagree with the architectural behavior at A=61..63.
//
// Both operand ranges therefore cap at 60. Modeling SPL/SPH/SREG
// IN/OUT correctly would require reproducing the system-layer sync
// inside `avr_execute_io`; deferred.

pub(super) const AVR_IN_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d",
        kind: OperandKind::Register { max: 31 },
    },
    OperandDef {
        name: "a",
        kind: OperandKind::Immediate { min: 0, max: 60 },
    },
    OperandDef {
        name: "init_io_value",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

pub(super) const AVR_OUT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "d",
        kind: OperandKind::Register { max: 31 },
    },
    OperandDef {
        name: "a",
        // PINx exclusion (PINB=3 / PINC=6 / PIND=9) plus the
        // SPL/SPH/SREG exclusion (61..63) above. Combined safe range:
        // A ∈ 16..=60.
        kind: OperandKind::Immediate { min: 16, max: 60 },
    },
    OperandDef {
        name: "init_io_value",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

/// I/O-aware execute adapter. Pre-loads `state.io_window` into the
/// bus's I/O register space (using `io_write` directly to bypass the
/// PINx interception path, since `io_window` semantically mirrors
/// `io_regs`), runs `execute()`, then mirrors regs and reads
/// `io_window` back from `io_regs`.
pub(super) fn avr_execute_io(state: &mut AvrTestState, _mock_bus: &mut MockBus) {
    let pc = state.cpu.pc as usize;
    let word1 = u16::from_le_bytes([state.flash[pc * 2], state.flash[pc * 2 + 1]]);
    let word2 = if pc * 2 + 3 < state.flash.len() {
        u16::from_le_bytes([state.flash[pc * 2 + 2], state.flash[pc * 2 + 3]])
    } else {
        0
    };

    let Decoded { insn, words } = decode(word1, word2);
    state.cpu.pc += words as u32;

    let mut avr_bus = Atmega328pBus::new();
    avr_bus.reg_shadow = state.cpu.r;
    avr_bus.clear_dirty();

    // Pre-load I/O window directly into io_regs (bypass PINx routing).
    for (i, &b) in state.io_window.iter().enumerate() {
        avr_bus.io_write(0x20 + i as u32, b);
    }

    execute(&mut state.cpu, &mut avr_bus, &AvrBusCtx, &state.flash, insn)
        .expect("execute should succeed on well-formed AVR I/O instruction");

    for i in 0..32 {
        if avr_bus.reg_dirty[i] {
            state.cpu.r[i] = avr_bus.reg_shadow[i];
        }
    }

    for (i, slot) in state.io_window.iter_mut().enumerate() {
        *slot = avr_bus.io_read(0x20 + i as u32);
    }

    // Capture PINx toggle state so CBI/SBI properties can verify the
    // pinx_written path on PINB/PINC/PIND addresses.
    for i in 0..3 {
        let (dirty, value) = avr_bus.pinx_toggle(i);
        state.pinx_dirty[i] = dirty;
        state.pinx_window[i] = value;
    }
}

pub(super) fn avr_setup_in_out_inner(state: &mut AvrTestState, ops: &[u64], base: u16) {
    let d = ops[0] as u16 & 0x1F;
    let a = ops[1] as u16 & 0x3F;
    let init_io_value = ops[2] as u8;
    let init_rd = ops[3] as u8;

    let word: u16 = base | ((a & 0x30) << 5) | (d << 4) | (a & 0x0F);
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;

    // Seed all GPRs (Rd is overwritten below).
    seed_all_gprs(state, (init_io_value as u32) ^ ((a as u32) << 16));
    state.cpu.r[d as usize] = init_rd;

    // Seed io_window with a deterministic per-byte pattern so the
    // "other io bytes unchanged" check is non-trivial. Then plant
    // the targeted byte at index a.
    for (i, slot) in state.io_window.iter_mut().enumerate() {
        *slot = init_io_value.wrapping_add(i as u8);
    }
    state.io_window[a as usize] = init_io_value;
}

pub(super) fn setup_avr_in(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_in_out_inner(state, ops, 0xB000);
}

pub(super) fn setup_avr_out(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_in_out_inner(state, ops, 0xB800);
}

// ---------------------------------------------------------------------------
// CBI / SBI — single-bit clear/set on lower I/O register
// ---------------------------------------------------------------------------
//
// CBI A, b   (0x9800 | a<<3 | b)   io[A] ← io[A] & ~(1<<b)
// SBI A, b   (0x9A00 | a<<3 | b)   io[A] ← io[A] |  (1<<b)
//
// `A` is a 5-bit operand (0..=31, mapping to data 0x20..=0x3F),
// strictly narrower than IN/OUT's 6-bit field. PINx (A=3/6/9)
// excluded for the same reason as OUT — the executor's PINx handling
// uses write-1-to-toggle semantics that don't match the io_regs
// read-back model. SPL/SPH/SREG are at data 0x5D..=0x5F, beyond
// CBI/SBI's reachable range, so the SPL/SPH/SREG concern from
// IN/OUT does not apply here.

pub(super) const AVR_CBI_SBI_FIELDS: &[OperandField] = &[
    OperandField {
        name: "a",
        bits: &[BitRange { lsb: 3, width: 5 }],
    },
    OperandField {
        name: "b",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
];

pub(super) const AVR_CBI_SBI_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "a",
        // Full 5-bit range. PINx (a=3/6/9) is handled inside the
        // property via [`is_pinx_a`] — for those addresses the
        // executor writes to `pinx_written`, so io_regs (and thus
        // io_window) stays unchanged, which the property branch
        // accepts.
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "b",
        kind: OperandKind::Immediate { min: 0, max: 7 },
    },
    OperandDef {
        name: "init_io_value",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

pub(super) fn avr_setup_cbi_sbi_inner(state: &mut AvrTestState, ops: &[u64], base: u16) {
    let a = ops[0] as u16 & 0x1F;
    let b = ops[1] as u16 & 0x07;
    let init_io_value = ops[2] as u8;
    let init_sreg = ops[3] as u8;

    let word: u16 = base | (a << 3) | b;
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    state.cpu.pc = 0;
    state.cpu.sreg = init_sreg;
    seed_all_gprs(state, (init_io_value as u32) ^ ((init_sreg as u32) << 8));

    for (i, slot) in state.io_window.iter_mut().enumerate() {
        *slot = init_io_value.wrapping_add(i as u8);
    }
    state.io_window[a as usize] = init_io_value;
}

pub(super) fn setup_avr_cbi(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_cbi_sbi_inner(state, ops, 0x9800);
}

pub(super) fn setup_avr_sbi(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_cbi_sbi_inner(state, ops, 0x9A00);
}

/// True if A is one of PINB(3) / PINC(6) / PIND(9). The bus's write
/// path routes writes to those addresses through `pinx_written`
/// instead of `io_regs`, so CBI/SBI on PINx leaves io_window
/// unchanged. Used by the property layer to special-case those
/// three addresses.
#[inline]
pub(super) fn is_pinx_a(a: u8) -> bool {
    matches!(a, 3 | 6 | 9)
}

// ---------------------------------------------------------------------------
// SBIC / SBIS — skip if I/O bit clear/set
// ---------------------------------------------------------------------------
//
// SBIC A, b   (0x9900 | a<<3 | b)   skip next if io[A][b] == 0
// SBIS A, b   (0x9B00 | a<<3 | b)   skip next if io[A][b] == 1
//
// Combines the skip framework (Step 32: next-instruction-width
// dependent PC advance) with the I/O framework (Step 45: io_window
// pre-load into bus). The read path goes through `bus.read8(0x20+A)`
// which delivers `io_regs[A]` for *every* address (including PINx —
// reads aren't intercepted, only writes are), so the full A range
// 0..=31 is covered.

pub(super) const AVR_SBIC_SBIS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "a",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "b",
        kind: OperandKind::Immediate { min: 0, max: 7 },
    },
    OperandDef {
        name: "init_io_value",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "next_word_count",
        kind: OperandKind::Immediate { min: 1, max: 2 },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

/// Execute adapter combining I/O pre-load/readback with skip's
/// next-instruction-width PC advance. Direct merge of
/// [`avr_execute_io`] and [`avr_execute_skip`].
pub(super) fn avr_execute_io_skip(state: &mut AvrTestState, _mock_bus: &mut MockBus) {
    let pc = state.cpu.pc as usize;
    let word1 = u16::from_le_bytes([state.flash[pc * 2], state.flash[pc * 2 + 1]]);
    let word2 = if pc * 2 + 3 < state.flash.len() {
        u16::from_le_bytes([state.flash[pc * 2 + 2], state.flash[pc * 2 + 3]])
    } else {
        0
    };

    let Decoded { insn, words } = decode(word1, word2);
    state.cpu.pc += words as u32;

    let mut avr_bus = Atmega328pBus::new();
    avr_bus.reg_shadow = state.cpu.r;
    avr_bus.clear_dirty();

    for (i, &b) in state.io_window.iter().enumerate() {
        avr_bus.io_write(0x20 + i as u32, b);
    }

    let result = execute(&mut state.cpu, &mut avr_bus, &AvrBusCtx, &state.flash, insn)
        .expect("execute should succeed on well-formed AVR I/O-skip instruction");

    for i in 0..32 {
        if avr_bus.reg_dirty[i] {
            state.cpu.r[i] = avr_bus.reg_shadow[i];
        }
    }

    for (i, slot) in state.io_window.iter_mut().enumerate() {
        *slot = avr_bus.io_read(0x20 + i as u32);
    }
    for i in 0..3 {
        let (dirty, value) = avr_bus.pinx_toggle(i);
        state.pinx_dirty[i] = dirty;
        state.pinx_window[i] = value;
    }

    if result.skip_next {
        let next_pc = state.cpu.pc as usize;
        let next_word1 =
            u16::from_le_bytes([state.flash[next_pc * 2], state.flash[next_pc * 2 + 1]]);
        let next_word2 = if next_pc * 2 + 3 < state.flash.len() {
            u16::from_le_bytes([state.flash[next_pc * 2 + 2], state.flash[next_pc * 2 + 3]])
        } else {
            0
        };
        let Decoded {
            words: next_words, ..
        } = decode(next_word1, next_word2);
        state.cpu.pc += next_words as u32;
    }
}

pub(super) fn avr_setup_sbic_sbis_inner(state: &mut AvrTestState, ops: &[u64], base: u16) {
    let a = ops[0] as u16 & 0x1F;
    let b = ops[1] as u16 & 0x07;
    let init_io_value = ops[2] as u8;
    let next_words = ops[3] as u8;
    let init_sreg = ops[4] as u8;

    let word: u16 = base | (a << 3) | b;
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    write_next_insn_filler(state, next_words);
    state.cpu.pc = 0;
    state.cpu.sreg = init_sreg;
    seed_all_gprs(state, (init_io_value as u32) ^ ((init_sreg as u32) << 8));

    for (i, slot) in state.io_window.iter_mut().enumerate() {
        *slot = init_io_value.wrapping_add(i as u8);
    }
    state.io_window[a as usize] = init_io_value;
}

pub(super) fn setup_avr_sbic(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_sbic_sbis_inner(state, ops, 0x9900);
}

pub(super) fn setup_avr_sbis(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_sbic_sbis_inner(state, ops, 0x9B00);
}
