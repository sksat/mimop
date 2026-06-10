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

// ---------------------------------------------------------------------------
// BL label (Thumb-2, T1) — Phase S-2 Step 2 spike
// ---------------------------------------------------------------------------
//
// BL is the Phase S-2 canonical 32-bit (4-byte) Thumb-2 instruction test
// case (DESIGN.md §13.7 "3 命令紙上設計"). It stresses three aspects of
// the IR that Thumb-16 cannot exercise:
//
// 1. **Two-halfword encoding**: the instruction word spans two 16-bit
//    reads at `pc` and `pc+2`. The runner's `write_instruction_word`
//    with `encoding.width = 4` must produce the correct LE byte layout
//    so that `bus.read16(pc)` returns hw1 and `bus.read16(pc+2)` returns
//    hw2.
//
// 2. **Wide spread bit field**: the encoded immediate is distributed
//    across 5 slices of both halfwords (S, J1, J2, imm10, imm11), some
//    in hw1 and some in hw2. The runner's MSB-first split-field
//    assembler must handle BitRange slices that cross the halfword
//    boundary.
//
// 3. **Non-linear bit derivation**: the architectural branch offset
//    uses `I1 = !(J1 XOR S)` and `I2 = !(J2 XOR S)`. We do NOT ask the
//    runner to perform this XOR — instead, the operand is the *raw*
//    24-bit `S:J1:J2:imm10:imm11` pattern the hardware would see on
//    the wire, and the properties decode it with the same formula as
//    `cpu::decode::decode` to compute the reference target.
//
// # Encoding layout (ARMv8-M ARM A7.7.18, T1 form)
//
// ```text
//   hw1: 11110 S imm10             bits [15:11]=11110 (fixed),
//                                  bit  [10]=S,
//                                  bits [9:0]=imm10
//   hw2: 11 J1 1 J2 imm11           bits [15:14]=11 (fixed),
//                                  bit  [13]=J1,
//                                  bit  [12]=1 (fixed, this bit distinguishes
//                                  BL from the unconditional B.W T4 form,
//                                  which shares the outer hw1/hw2[15:14]
//                                  pattern but clears hw2[12]),
//                                  bit  [11]=J2,
//                                  bits [10:0]=imm11
// ```
//
// In the `u32` word the runner assembles, `hw1` occupies bits `[15:0]`
// and `hw2` occupies bits `[31:16]`, matching the `write32` LE layout.
// So the base word (all variable bits zero) is:
//
// ```text
//   hw1 = 0b1111_0000_0000_0000 = 0xF000
//   hw2 = 0b1101_0000_0000_0000 = 0xD000
//   base = (hw2 << 16) | hw1    = 0xD000_F000
// ```
//
// The encoded-immediate operand is a single 24-bit logical value
// `v = S:J1:J2:imm10:imm11` (MSB-first), whose bits are distributed
// via five `BitRange` slices.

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

fn setup_bl(_state: &mut CpuState, _bus: &mut MockBus, _operands: &[u64]) {
    // BL has no environment operands — only the encoded_imm is
    // generated, and the runner has already placed its bit pattern into
    // the instruction word via `write_instruction_word`. No register
    // pre-state is needed. PC and LR pre-conditions are set by the test
    // crate's `init_rp2350_state` helper.
}

fn execute_bl(state: &mut CpuState, bus: &mut MockBus) {
    execute_one(state, bus, &()).expect("execute_one should succeed on well-formed BL");
}

// ---- Properties ----

fn prop_bl_lr(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    // LR = (pre_pc + 4) | 1 — "next instruction | Thumb bit".
    let expected = pre.reg.pc.wrapping_add(4) | 1;
    if post.reg.lr == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BL LR is not (next_pc | 1); expected link to next Thumb instruction",
        ))
    }
}

fn prop_bl_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let encoded = ops[0] as u32;
    let offset = bl_offset_from_encoded(encoded);
    let expected = pre.reg.pc.wrapping_add(4).wrapping_add(offset as u32);
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BL PC target mismatch against reference decoder",
        ))
    }
}

fn prop_bl_flags_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.apsr == post.reg.apsr {
        Ok(())
    } else {
        Err(PropFailure::new("BL modified APSR (should be unchanged)"))
    }
}

// ---- Spec ----

const BL_ENCODING: Encoding = Encoding {
    // hw1 = 0xF000 (bits [15:11] = 11110)
    // hw2 = 0xD000 (bits [15:14] = 11, bit [12] = 1)
    // In the u32 word: (hw2 << 16) | hw1
    base: 0xD000_F000,
    width: 4,
    operand_fields: &[OperandField {
        name: "encoded_imm",
        // MSB-first 24-bit logical operand `v = S:J1:J2:imm10:imm11`
        // distributed across five slices of the u32 encoding:
        //   v[23]    = S        → u32 bit 10 (hw1 bit 10)
        //   v[22]    = J1       → u32 bit 29 (hw2 bit 13)
        //   v[21]    = J2       → u32 bit 27 (hw2 bit 11)
        //   v[20:11] = imm10    → u32 bits  [9:0] (hw1 bits [9:0])
        //   v[10:0]  = imm11    → u32 bits [26:16] (hw2 bits [10:0])
        // Total width: 1 + 1 + 1 + 10 + 11 = 24 bits.
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 29, width: 1 },
            BitRange { lsb: 27, width: 1 },
            BitRange { lsb: 0, width: 10 },
            BitRange { lsb: 16, width: 11 },
        ],
    }],
};

const BL_OPERANDS: &[OperandDef] = &[OperandDef {
    name: "encoded_imm",
    // 24 bits: any value in [0, 0xFF_FFFF] is a valid wire pattern.
    // The runner will drive the full range through proptest.
    kind: OperandKind::Immediate {
        min: 0,
        max: 0xFF_FFFF,
    },
}];

const BL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "LR == (pre_pc + 4) | 1",
        check: PropertyCheck::Custom(prop_bl_lr),
    },
    Property {
        name: "PC == (pre_pc + 4) + signed_branch_offset",
        check: PropertyCheck::Custom(prop_bl_pc),
    },
    Property {
        name: "APSR flags unchanged",
        check: PropertyCheck::Custom(prop_bl_flags_unchanged),
    },
];

/// RP2350 Thumb-2 `BL label` (T1 encoding) specification.
///
/// See the section comment above for the encoding layout and the
/// rationale for expressing `I1 = !(J1 XOR S)` / `I2 = !(J2 XOR S)` in
/// the property check rather than in the bit-field layout.
pub const BL: InstructionSpec<CpuState> = InstructionSpec {
    name: "BL (Thumb-2, T1)",
    encoding: BL_ENCODING,
    operands: BL_OPERANDS,
    setup: setup_bl,
    execute: execute_bl,
    properties: BL_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Hand-computed fixture table for `bl_offset_from_encoded`
// ---------------------------------------------------------------------------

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
// Phase S-2 Step 61 — RP2350 Thumb-16 shift family + CMP / MOVS imm8
// ===========================================================================
//
// Ports the four register-form shifts (LSLS / LSRS / ASRS / RORS),
// CMP register-form, and MOVS immediate-8 from the RP2040 spec set.
// All Thumb-16 base subset, encoding-identical between M0+ and M33.

use essiun_core::isa_spec::bv::{asr_c_u32, lsl_c_u32, lsr_c_u32, ror_c_u32};

// Local shift_spec! macro — same shape as the RP2040 version
// (soc/rp2040/src/isa_spec/shift_reg.rs). Keeps each shift's
// per-spec functions / encoding / operand / property arrays
// generated from a single declaration.
macro_rules! rp2350_shift_spec {
    (
        $name:ident,
        $name_str:expr,
        $base:expr,
        $reference:ident,
        $op_desc:expr,
        $prop_result:ident,
        $prop_n:ident,
        $prop_z:ident,
        $prop_c:ident,
        $encoding_const:ident,
        $operands_const:ident,
        $properties_const:ident $(,)?
    ) => {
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

        const $encoding_const: Encoding = Encoding {
            base: $base,
            width: 2,
            operand_fields: REG2_RDN_FIELDS,
        };

        const $operands_const: &[OperandDef] = REG2_RDN_OPERANDS;

        const $properties_const: &[Property<CpuState>] = &[
            Property {
                name: concat!("result == ", $op_desc),
                check: PropertyCheck::Custom($prop_result),
            },
            Property {
                name: "N == bit31(result)",
                check: PropertyCheck::Custom($prop_n),
            },
            Property {
                name: "Z == (result == 0)",
                check: PropertyCheck::Custom($prop_z),
            },
            Property {
                name: "C == shift carry-out (or preserved if shift == 0)",
                check: PropertyCheck::Custom($prop_c),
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

        pub const $name: InstructionSpec<CpuState> = InstructionSpec {
            name: $name_str,
            encoding: $encoding_const,
            operands: $operands_const,
            setup: setup_reg2,
            execute: execute_thumb16,
            properties: $properties_const,
        };
    };
}

rp2350_shift_spec!(
    LSLS,
    "LSLS (Thumb-16, register)",
    0x0000_4080,
    lsl_c_u32,
    "Rdn << (Rs & 0xFF)",
    prop_lsls_result,
    prop_lsls_flag_n,
    prop_lsls_flag_z,
    prop_lsls_flag_c,
    LSLS_ENCODING,
    LSLS_OPERANDS,
    LSLS_PROPERTIES,
);

rp2350_shift_spec!(
    LSRS,
    "LSRS (Thumb-16, register)",
    0x0000_40C0,
    lsr_c_u32,
    "Rdn >> (Rs & 0xFF)",
    prop_lsrs_result,
    prop_lsrs_flag_n,
    prop_lsrs_flag_z,
    prop_lsrs_flag_c,
    LSRS_ENCODING,
    LSRS_OPERANDS,
    LSRS_PROPERTIES,
);

rp2350_shift_spec!(
    ASRS,
    "ASRS (Thumb-16, register)",
    0x0000_4100,
    asr_c_u32,
    "(Rdn as i32) >> (Rs & 0xFF)",
    prop_asrs_result,
    prop_asrs_flag_n,
    prop_asrs_flag_z,
    prop_asrs_flag_c,
    ASRS_ENCODING,
    ASRS_OPERANDS,
    ASRS_PROPERTIES,
);

rp2350_shift_spec!(
    RORS,
    "RORS (Thumb-16, register)",
    0x0000_41C0,
    ror_c_u32,
    "Rdn.rotate_right((Rs & 0xFF) & 31)",
    prop_rors_result,
    prop_rors_flag_n,
    prop_rors_flag_z,
    prop_rors_flag_c,
    RORS_ENCODING,
    RORS_OPERANDS,
    RORS_PROPERTIES,
);

// =============================== CMP (register) ===============================
//
// Encoding `0100_0010_10mm_mNNN` (0x4280). Same 2-register Rn/Rm
// layout as ANDS but with a different name (Rn for compare, source-only).
// Computes Rn - Rm and sets all 4 flags from `add_with_carry_u32(Rn, !Rm, true)`
// — the ARM "no-borrow" carry convention. No register write.

const CMP_REG_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
];

const CMP_REG_OPERANDS: &[OperandDef] = &[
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

const CMP_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "N == bit31(Rn - Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
                    true,
                );
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (Rn - Rm == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    !pre.reg.r[ops[1] as usize],
                    true,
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
                    true,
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

pub const CMP_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP (Thumb-16, 2-register)",
    encoding: Encoding {
        base: 0x0000_4280,
        width: 2,
        operand_fields: CMP_REG_FIELDS,
    },
    operands: CMP_REG_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: CMP_REG_PROPERTIES,
};

// =============================== MOVS Rd, #imm8 ===============================
//
// Encoding `0010_0ddd_iiii_iiii` (0x2000). Move 8-bit unsigned immediate
// to Rd. N ← 0 (since imm8 fits in low 8 bits, bit 31 always 0); Z ← (imm8 == 0);
// C, V unchanged.

const MOVS_IMM8_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const MOVS_IMM8_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

fn setup_movs_imm8(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {
    // Rd is overwritten by execute; nothing to seed.
}

const MOVS_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == imm8",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |_pre: &CpuState, ops: &[u64]| ops[1],
        },
    },
    Property {
        name: "N == 0 (imm8 fits in low byte)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |_pre: &CpuState, _ops: &[u64]| false,
        },
    },
    Property {
        name: "Z == (imm8 == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |_pre: &CpuState, ops: &[u64]| ops[1] == 0,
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

pub const MOVS_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOVS Rd, #imm8 (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_2000,
        width: 2,
        operand_fields: MOVS_IMM8_FIELDS,
    },
    operands: MOVS_IMM8_OPERANDS,
    setup: setup_movs_imm8,
    execute: execute_thumb16,
    properties: MOVS_IMM8_PROPERTIES,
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

// ===========================================================================
// Phase S-2 Step 64 — RP2350 extend / byte-reverse family (6 specs)
// ===========================================================================
//
// SXTH / SXTB / UXTH plus REV / REV16 / REVSH. All six share the
// 2-register Rd/Rm layout already used by UXTB and have no flag
// effects (APSR fully preserved). Encoding bases:
//
//   SXTH   0xB200    Rd ← (Rm[15:0] sign-extended to 32)
//   SXTB   0xB240    Rd ← (Rm[7:0]  sign-extended to 32)
//   UXTH   0xB280    Rd ← (Rm[15:0] zero-extended)
//   REV    0xBA00    Rd ← Rm.swap_bytes()             (full 32-bit reverse)
//   REV16  0xBA40    Rd ← byte-swap within each halfword
//   REVSH  0xBAC0    Rd ← byte-swap low halfword, sign-extend to 32

const EXTEND_REVERSE_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
];

const EXTEND_REVERSE_OPERANDS: &[OperandDef] = &[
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

fn setup_extend_reverse(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rm = ops[1] as usize;
    state.reg.r[rm] = ops[2] as u32;
}

/// All six extend/reverse specs assert APSR is fully preserved.
fn prop_extend_reverse_apsr_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.apsr == post.reg.apsr {
        Ok(())
    } else {
        Err(PropFailure::new(
            "extend/reverse instruction must not modify APSR",
        ))
    }
}

// =============================== SXTH ===============================

const SXTH_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == sign_extend(Rm[15:0])",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                ((pre.reg.r[ops[1] as usize] as i16 as i32) as u32) as u64
            },
        },
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_extend_reverse_apsr_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const SXTH: InstructionSpec<CpuState> = InstructionSpec {
    name: "SXTH Rd, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_B200,
        width: 2,
        operand_fields: EXTEND_REVERSE_FIELDS,
    },
    operands: EXTEND_REVERSE_OPERANDS,
    setup: setup_extend_reverse,
    execute: execute_thumb16,
    properties: SXTH_PROPERTIES,
};

// =============================== SXTB ===============================

const SXTB_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == sign_extend(Rm[7:0])",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                ((pre.reg.r[ops[1] as usize] as i8 as i32) as u32) as u64
            },
        },
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_extend_reverse_apsr_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const SXTB: InstructionSpec<CpuState> = InstructionSpec {
    name: "SXTB Rd, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_B240,
        width: 2,
        operand_fields: EXTEND_REVERSE_FIELDS,
    },
    operands: EXTEND_REVERSE_OPERANDS,
    setup: setup_extend_reverse,
    execute: execute_thumb16,
    properties: SXTB_PROPERTIES,
};

// =============================== UXTH ===============================

const UXTH_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rm & 0xFFFF",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| (pre.reg.r[ops[1] as usize] & 0xFFFF) as u64,
        },
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_extend_reverse_apsr_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const UXTH: InstructionSpec<CpuState> = InstructionSpec {
    name: "UXTH Rd, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_B280,
        width: 2,
        operand_fields: EXTEND_REVERSE_FIELDS,
    },
    operands: EXTEND_REVERSE_OPERANDS,
    setup: setup_extend_reverse,
    execute: execute_thumb16,
    properties: UXTH_PROPERTIES,
};

// =============================== REV ===============================
//
// 32-bit byte reverse: result[31:24] = Rm[7:0], etc.

const REV_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rm.swap_bytes()",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| pre.reg.r[ops[1] as usize].swap_bytes() as u64,
        },
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_extend_reverse_apsr_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const REV: InstructionSpec<CpuState> = InstructionSpec {
    name: "REV Rd, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BA00,
        width: 2,
        operand_fields: EXTEND_REVERSE_FIELDS,
    },
    operands: EXTEND_REVERSE_OPERANDS,
    setup: setup_extend_reverse,
    execute: execute_thumb16,
    properties: REV_PROPERTIES,
};

// =============================== REV16 ===============================
//
// Byte-swap within each halfword: high halfword bytes swap, low halfword
// bytes swap. Equivalent to swapping byte-pairs (1↔0, 3↔2).

fn rev16_u32(v: u32) -> u32 {
    ((v & 0x00FF_00FF) << 8) | ((v >> 8) & 0x00FF_00FF)
}

const REV16_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == byte-swap each halfword of Rm",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| rev16_u32(pre.reg.r[ops[1] as usize]) as u64,
        },
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_extend_reverse_apsr_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const REV16: InstructionSpec<CpuState> = InstructionSpec {
    name: "REV16 Rd, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BA40,
        width: 2,
        operand_fields: EXTEND_REVERSE_FIELDS,
    },
    operands: EXTEND_REVERSE_OPERANDS,
    setup: setup_extend_reverse,
    execute: execute_thumb16,
    properties: REV16_PROPERTIES,
};

// =============================== REVSH ===============================
//
// Byte-swap the low halfword of Rm and sign-extend to 32 bits:
//   result[15:8] = Rm[7:0]
//   result[7:0]  = Rm[15:8]
//   result[31:16] = sign extension of result[15]

fn revsh_u32(v: u32) -> u32 {
    let swapped = (((v & 0xFF) as u16) << 8) | (((v >> 8) & 0xFF) as u16);
    (swapped as i16 as i32) as u32
}

const REVSH_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == sign_extend(byte-swap(Rm[15:0]))",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| revsh_u32(pre.reg.r[ops[1] as usize]) as u64,
        },
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_extend_reverse_apsr_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const REVSH: InstructionSpec<CpuState> = InstructionSpec {
    name: "REVSH Rd, Rm (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BAC0,
        width: 2,
        operand_fields: EXTEND_REVERSE_FIELDS,
    },
    operands: EXTEND_REVERSE_OPERANDS,
    setup: setup_extend_reverse,
    execute: execute_thumb16,
    properties: REVSH_PROPERTIES,
};

// ===========================================================================
// Phase S-2 Step 65 — RP2350 system hint family (6 specs)
// ===========================================================================
//
// No-operand 16-bit instructions; encoding is the entire word.
//
//   NOP    0xBF00   no-op
//   YIELD  0xBF10   yield hint (treated as NOP by current executor)
//   WFE    0xBF20   wait for event — sets state.wfe_requested
//   SEV    0xBF40   send event       — sets state.sev_requested
//   CPSIE i  0xB662 enable interrupts (PRIMASK ← 0)
//   CPSID i  0xB672 disable interrupts (PRIMASK ← 1)
//
// All six preserve r0..r12, sp_main, sp_process, and APSR. WFE/SEV
// only flip the `wfe_requested` / `sev_requested` flags; CPSIE/CPSID
// only flip PRIMASK. PC advances by 2.

const SYS_HINT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "init_apsr_n",
        kind: OperandKind::Flag,
    },
    OperandDef {
        name: "init_apsr_z",
        kind: OperandKind::Flag,
    },
    OperandDef {
        name: "init_apsr_c",
        kind: OperandKind::Flag,
    },
    OperandDef {
        name: "init_apsr_v",
        kind: OperandKind::Flag,
    },
];

fn setup_sys_hint(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.apsr.n = ops[0] != 0;
    state.reg.apsr.z = ops[1] != 0;
    state.reg.apsr.c = ops[2] != 0;
    state.reg.apsr.v = ops[3] != 0;
}

/// All 13 GPRs (R0..R12) unchanged. Used by every system-hint spec
/// since none of them touch the register file.
fn prop_sys_hint_all_gprs_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    for i in 0..13 {
        if pre.reg.r[i] != post.reg.r[i] {
            return Err(PropFailure::new(
                "system-hint instruction must not modify any GPR",
            ));
        }
    }
    Ok(())
}

fn prop_sys_hint_apsr_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.apsr == post.reg.apsr {
        Ok(())
    } else {
        Err(PropFailure::new(
            "system-hint instruction must not modify APSR",
        ))
    }
}

fn prop_sys_hint_sp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.sp_main == post.reg.sp_main && pre.reg.sp_process == post.reg.sp_process {
        Ok(())
    } else {
        Err(PropFailure::new(
            "system-hint instruction must not modify SP_main or SP_process",
        ))
    }
}

// =============================== NOP / YIELD ===============================
//
// Pure no-ops. Bless current behavior: every observable bit of state
// is unchanged except PC.

fn prop_nop_wfe_requested_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.wfe_requested == post.wfe_requested {
        Ok(())
    } else {
        Err(PropFailure::new("NOP/YIELD must not set wfe_requested"))
    }
}

fn prop_nop_sev_requested_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.sev_requested == post.sev_requested {
        Ok(())
    } else {
        Err(PropFailure::new("NOP/YIELD must not set sev_requested"))
    }
}

fn prop_primask_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.primask == post.primask {
        Ok(())
    } else {
        Err(PropFailure::new("instruction must not modify PRIMASK"))
    }
}

const NOP_LIKE_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_all_gprs_unchanged),
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_apsr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_sp_unchanged),
    },
    Property {
        name: "wfe_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_wfe_requested_unchanged),
    },
    Property {
        name: "sev_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_sev_requested_unchanged),
    },
    Property {
        name: "PRIMASK unchanged",
        check: PropertyCheck::Custom(prop_primask_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const NOP: InstructionSpec<CpuState> = InstructionSpec {
    name: "NOP (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF00,
        width: 2,
        operand_fields: &[],
    },
    operands: SYS_HINT_OPERANDS,
    setup: setup_sys_hint,
    execute: execute_thumb16,
    properties: NOP_LIKE_PROPERTIES,
};

// NOP_RESERVED: catch-all spec for the 0xBF00..0xBFFF hint family.
// On M33 the IT block (0xBFXY where Y in 1..15) and the 5 named hints
// (NOP/YIELD/WFE/WFI/SEV at 0xBF00/10/30/40 — note SEV is 0x40 here,
// not 0x40 like rp2040) cover most of the range; what's left is 11
// reserved hint encodings (0xBF50/60/.../0xBFF0) that the decoder
// fires as `Nop`. The encoded `hint` operand is sidecar metadata —
// the matcher uses a `match_guard` (in `decoder_match_full.rs`) to
// limit this spec to those 11 encodings, mirroring rp2040's pattern.
const NOP_RESERVED_FIELDS: &[OperandField] = &[OperandField {
    name: "hint",
    bits: &[BitRange { lsb: 0, width: 8 }],
}];

pub const NOP_RESERVED_OP_HINT: usize = 0;

const NOP_RESERVED_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "hint",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_apsr_n",
        kind: OperandKind::Flag,
    },
    OperandDef {
        name: "init_apsr_z",
        kind: OperandKind::Flag,
    },
    OperandDef {
        name: "init_apsr_c",
        kind: OperandKind::Flag,
    },
    OperandDef {
        name: "init_apsr_v",
        kind: OperandKind::Flag,
    },
];

fn setup_nop_reserved(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.apsr.n = ops[1] != 0;
    state.reg.apsr.z = ops[2] != 0;
    state.reg.apsr.c = ops[3] != 0;
    state.reg.apsr.v = ops[4] != 0;
}

pub const NOP_RESERVED: InstructionSpec<CpuState> = InstructionSpec {
    name: "NOP-equivalent reserved hint (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF00,
        width: 2,
        operand_fields: NOP_RESERVED_FIELDS,
    },
    operands: NOP_RESERVED_OPERANDS,
    setup: setup_nop_reserved,
    execute: execute_thumb16,
    properties: NOP_LIKE_PROPERTIES,
};

pub const YIELD: InstructionSpec<CpuState> = InstructionSpec {
    name: "YIELD (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF10,
        width: 2,
        operand_fields: &[],
    },
    operands: SYS_HINT_OPERANDS,
    setup: setup_sys_hint,
    execute: execute_thumb16,
    properties: NOP_LIKE_PROPERTIES,
};

/// WFI (Wait For Interrupt) — Thumb-16 hint, 0xBF30. NOP for the
/// current single-core simulation: no architectural state changes.
pub const WFI: InstructionSpec<CpuState> = InstructionSpec {
    name: "WFI (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF30,
        width: 2,
        operand_fields: &[],
    },
    operands: SYS_HINT_OPERANDS,
    setup: setup_sys_hint,
    execute: execute_thumb16,
    properties: NOP_LIKE_PROPERTIES,
};

// =============================== WFE ===============================
//
// `wfe_requested ← true`; every other observable state unchanged.

fn prop_wfe_requested_set(
    _pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.wfe_requested {
        Ok(())
    } else {
        Err(PropFailure::new("WFE must set wfe_requested = true"))
    }
}

const WFE_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_all_gprs_unchanged),
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_apsr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_sp_unchanged),
    },
    Property {
        name: "wfe_requested ← true",
        check: PropertyCheck::Custom(prop_wfe_requested_set),
    },
    Property {
        name: "sev_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_sev_requested_unchanged),
    },
    Property {
        name: "PRIMASK unchanged",
        check: PropertyCheck::Custom(prop_primask_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const WFE: InstructionSpec<CpuState> = InstructionSpec {
    name: "WFE (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF20,
        width: 2,
        operand_fields: &[],
    },
    operands: SYS_HINT_OPERANDS,
    setup: setup_sys_hint,
    execute: execute_thumb16,
    properties: WFE_PROPERTIES,
};

// =============================== SEV ===============================

fn prop_sev_requested_set(
    _pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.sev_requested {
        Ok(())
    } else {
        Err(PropFailure::new("SEV must set sev_requested = true"))
    }
}

const SEV_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_all_gprs_unchanged),
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_apsr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_sp_unchanged),
    },
    Property {
        name: "wfe_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_wfe_requested_unchanged),
    },
    Property {
        name: "sev_requested ← true",
        check: PropertyCheck::Custom(prop_sev_requested_set),
    },
    Property {
        name: "PRIMASK unchanged",
        check: PropertyCheck::Custom(prop_primask_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const SEV: InstructionSpec<CpuState> = InstructionSpec {
    name: "SEV (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF40,
        width: 2,
        operand_fields: &[],
    },
    operands: SYS_HINT_OPERANDS,
    setup: setup_sys_hint,
    execute: execute_thumb16,
    properties: SEV_PROPERTIES,
};

// =============================== CPSIE i / CPSID i ===============================

fn prop_cpsie_primask_clear(
    _pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if !post.primask {
        Ok(())
    } else {
        Err(PropFailure::new(
            "CPSIE i must clear PRIMASK (interrupts enabled)",
        ))
    }
}

fn prop_cpsid_primask_set(
    _pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.primask {
        Ok(())
    } else {
        Err(PropFailure::new(
            "CPSID i must set PRIMASK (interrupts disabled)",
        ))
    }
}

const CPSIE_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_all_gprs_unchanged),
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_apsr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_sp_unchanged),
    },
    Property {
        name: "wfe_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_wfe_requested_unchanged),
    },
    Property {
        name: "sev_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_sev_requested_unchanged),
    },
    Property {
        name: "PRIMASK ← 0",
        check: PropertyCheck::Custom(prop_cpsie_primask_clear),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const CPSIE: InstructionSpec<CpuState> = InstructionSpec {
    name: "CPSIE i (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_B662,
        width: 2,
        operand_fields: &[],
    },
    operands: SYS_HINT_OPERANDS,
    setup: setup_sys_hint,
    execute: execute_thumb16,
    properties: CPSIE_PROPERTIES,
};

const CPSID_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_all_gprs_unchanged),
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_apsr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_sp_unchanged),
    },
    Property {
        name: "wfe_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_wfe_requested_unchanged),
    },
    Property {
        name: "sev_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_sev_requested_unchanged),
    },
    Property {
        name: "PRIMASK ← 1",
        check: PropertyCheck::Custom(prop_cpsid_primask_set),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const CPSID: InstructionSpec<CpuState> = InstructionSpec {
    name: "CPSID i (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_B672,
        width: 2,
        operand_fields: &[],
    },
    operands: SYS_HINT_OPERANDS,
    setup: setup_sys_hint,
    execute: execute_thumb16,
    properties: CPSID_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 66 — Thumb-16 Stack ops (PUSH / PUSH_LR / POP / POP_PC)
// ---------------------------------------------------------------------------
//
// Encodings are identical to ARMv6-M (Cortex-M0+). Ported from the
// RP2040 spec ([soc/rp2040/src/isa_spec/multi_reg.rs]) — see that file
// for the full design rationale around register-list operands and the
// stack mid-window placement.
//
// | Mnemonic   | Base   | list domain | Always pushed/popped |
// |------------|--------|-------------|----------------------|
// | PUSH       | 0xB400 | 1..=255     | r-list only          |
// | PUSH_LR    | 0xB500 | 0..=255     | r-list + LR          |
// | POP        | 0xBC00 | 1..=255     | r-list only          |
// | POP_PC     | 0xBD00 | 0..=255     | r-list + PC          |

fn iter_register_list(list: u8) -> impl Iterator<Item = u8> {
    (0..8u8).filter(move |i| list & (1 << i) != 0)
}

fn lower_count(list: u8, target_reg: u8) -> u32 {
    if target_reg >= 8 {
        return 0;
    }
    let mask = (1u8 << target_reg).wrapping_sub(1);
    (list & mask).count_ones()
}

fn derive_reg_value(salt: u32, r: u8) -> u32 {
    salt.wrapping_add((r as u32) << 24)
        .wrapping_add(0xC0DE_0000)
}

fn seed_low_regs_from_salt(state: &mut CpuState, salt: u32) {
    for r in 0u8..8 {
        state.reg.r[r as usize] = derive_reg_value(salt, r);
    }
}

const STACK_SETUP_OFFSET: u32 = 0x2000;

fn anchor_sp(state: &mut CpuState) {
    let new_sp = state.reg.pc.wrapping_add(STACK_SETUP_OFFSET);
    state.reg.set_sp(new_sp);
}

const PUSHPOP_FIELDS: &[OperandField] = &[OperandField {
    name: "register_list",
    bits: &[BitRange { lsb: 0, width: 8 }],
}];

const PUSHPOP_OP_LIST: usize = 0;
const PUSHPOP_OP_SEED: usize = 1;

const PUSH_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "register_list",
        kind: OperandKind::Immediate { min: 1, max: 255 },
    },
    OperandDef {
        name: "seed_salt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const PUSH_LR_OP_INIT_LR: usize = 2;

const PUSH_LR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "register_list",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "seed_salt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_LR",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_push(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let salt = ops[PUSHPOP_OP_SEED] as u32;
    seed_low_regs_from_salt(state, salt);
    anchor_sp(state);
}

fn setup_push_lr(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let salt = ops[PUSHPOP_OP_SEED] as u32;
    let init_lr = ops[PUSH_LR_OP_INIT_LR] as u32;
    seed_low_regs_from_salt(state, salt);
    state.reg.lr = init_lr;
    anchor_sp(state);
}

fn prop_push_sp_decrement(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
    extra_count: u32,
) -> Result<(), PropFailure> {
    let list = ops[PUSHPOP_OP_LIST] as u8;
    let count = list.count_ones() + extra_count;
    let expected = pre.reg.sp().wrapping_sub(4 * count);
    if post.reg.sp() == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "PUSH SP != pre.SP - 4 * (popcount(list) + M)",
        ))
    }
}

fn prop_push_no_lr_sp(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    prop_push_sp_decrement(pre, post, ops, 0)
}

fn prop_push_lr_sp(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    prop_push_sp_decrement(pre, post, ops, 1)
}

fn prop_low_regs_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.r != post.reg.r {
        Err(PropFailure::new("PUSH must not modify any GPR"))
    } else {
        Ok(())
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

fn check_pushed_words(
    pre: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
    extra_lr_at_top: bool,
) -> Result<(), PropFailure> {
    let list = ops[PUSHPOP_OP_LIST] as u8;
    let count = list.count_ones() + (extra_lr_at_top as u32);
    let sp_new = pre.reg.sp().wrapping_sub(4 * count);
    for i in iter_register_list(list) {
        let slot = lower_count(list, i);
        let addr = sp_new.wrapping_add(4 * slot);
        let actual = post_bus.peek_u32(addr);
        let expected = pre.reg.r[i as usize];
        if actual != expected {
            return Err(PropFailure::new(
                "PUSH stored word != pre.r[i] at expected stack slot",
            ));
        }
    }
    if extra_lr_at_top {
        let addr = sp_new.wrapping_add(4 * (count - 1));
        let actual = post_bus.peek_u32(addr);
        if actual != pre.reg.lr {
            return Err(PropFailure::new(
                "PUSH_LR stored LR slot != pre.lr at top of stack",
            ));
        }
    }
    Ok(())
}

fn prop_push_bus(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_pushed_words(pre, post_bus, ops, false)
}

fn prop_push_lr_bus(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_pushed_words(pre, post_bus, ops, true)
}

const PUSH_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "SP -= 4 * popcount(list)",
        check: PropertyCheck::Custom(prop_push_no_lr_sp),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_low_regs_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const PUSH_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[SP_new + 4 * lower_count(list, i)] == pre.r[i]",
    check: prop_push_bus,
}];

pub const PUSH: InstructionSpec<CpuState> = InstructionSpec {
    name: "PUSH (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_B400,
        width: 2,
        operand_fields: PUSHPOP_FIELDS,
    },
    operands: PUSH_OPERANDS,
    setup: setup_push,
    execute: execute_thumb16,
    properties: PUSH_PROPERTIES,
};

const PUSH_LR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "SP -= 4 * (popcount(list) + 1)",
        check: PropertyCheck::Custom(prop_push_lr_sp),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_low_regs_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const PUSH_LR_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "stack contents == pre.r[list bits] + pre.lr at top",
    check: prop_push_lr_bus,
}];

pub const PUSH_LR: InstructionSpec<CpuState> = InstructionSpec {
    name: "PUSH (Thumb-16, with LR)",
    encoding: Encoding {
        base: 0x0000_B500,
        width: 2,
        operand_fields: PUSHPOP_FIELDS,
    },
    operands: PUSH_LR_OPERANDS,
    setup: setup_push_lr,
    execute: execute_thumb16,
    properties: PUSH_LR_PROPERTIES,
};

// ===== POP / POP_PC =====

const POP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "register_list",
        kind: OperandKind::Immediate { min: 1, max: 255 },
    },
    OperandDef {
        name: "seed_salt",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0x3FFF_FFFE,
        },
    },
];

const POP_PC_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "register_list",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "seed_salt",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0x3FFF_FFFE,
        },
    },
];

fn derive_stack_word(salt: u32, slot: u32) -> u32 {
    salt.wrapping_add(slot.wrapping_mul(0x0001_0000))
        .wrapping_add(0x0BAD_0001)
        | 1
}

const POP_MAX_SLOTS: u32 = 9;

fn fill_stack_for_pop(bus: &mut MockBus, sp: u32, salt: u32) {
    for slot in 0..POP_MAX_SLOTS {
        let addr = sp.wrapping_add(slot * 4);
        let value = derive_stack_word(salt, slot);
        bus.write32(&(), addr, value)
            .expect("setup_pop: MockBus write32 inside the RAM window must succeed");
    }
}

fn setup_pop(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let salt = ops[PUSHPOP_OP_SEED] as u32;
    anchor_sp(state);
    fill_stack_for_pop(bus, state.reg.sp(), salt);
}

fn prop_pop_loaded_regs(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let list = ops[PUSHPOP_OP_LIST] as u8;
    let salt = ops[PUSHPOP_OP_SEED] as u32;
    for i in iter_register_list(list) {
        let slot = lower_count(list, i);
        let expected = derive_stack_word(salt, slot);
        if post.reg.r[i as usize] != expected {
            return Err(PropFailure::new(
                "POP r[i] != memory[SP_pre + 4 * lower_count(list, i)]",
            ));
        }
    }
    let _ = pre;
    Ok(())
}

fn prop_pop_sp_increment(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
    extra_count: u32,
) -> Result<(), PropFailure> {
    let list = ops[PUSHPOP_OP_LIST] as u8;
    let count = list.count_ones() + extra_count;
    let expected = pre.reg.sp().wrapping_add(4 * count);
    if post.reg.sp() == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "POP SP != pre.SP + 4 * (popcount(list) + P)",
        ))
    }
}

fn prop_pop_no_pc_sp(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    prop_pop_sp_increment(pre, post, ops, 0)
}

fn prop_pop_pc_sp(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    prop_pop_sp_increment(pre, post, ops, 1)
}

fn prop_pop_non_list_regs_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let list = ops[PUSHPOP_OP_LIST] as u8;
    for i in 0u8..8 {
        if list & (1 << i) == 0 && pre.reg.r[i as usize] != post.reg.r[i as usize] {
            return Err(PropFailure::new("POP modified a register not in the list"));
        }
    }
    Ok(())
}

const POP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "loaded registers match memory[SP_pre + slot]",
        check: PropertyCheck::Custom(prop_pop_loaded_regs),
    },
    Property {
        name: "registers not in list unchanged",
        check: PropertyCheck::Custom(prop_pop_non_list_regs_unchanged),
    },
    Property {
        name: "SP += 4 * popcount(list)",
        check: PropertyCheck::Custom(prop_pop_no_pc_sp),
    },
    Property {
        name: "inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const POP: InstructionSpec<CpuState> = InstructionSpec {
    name: "POP (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BC00,
        width: 2,
        operand_fields: PUSHPOP_FIELDS,
    },
    operands: POP_OPERANDS,
    setup: setup_pop,
    execute: execute_thumb16,
    properties: POP_PROPERTIES,
};

fn prop_pop_pc_target(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let list = ops[PUSHPOP_OP_LIST] as u8;
    let salt = ops[PUSHPOP_OP_SEED] as u32;
    let count = list.count_ones() + 1;
    let pc_slot = count - 1;
    let stacked_pc = derive_stack_word(salt, pc_slot);
    let expected = stacked_pc & !1;
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "POP_PC PC != memory[SP_pre + 4 * (count - 1)] & !1",
        ))
    }
}

const POP_PC_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "loaded registers match memory[SP_pre + slot]",
        check: PropertyCheck::Custom(prop_pop_loaded_regs),
    },
    Property {
        name: "PC == memory[SP_pre + 4 * (count - 1)] & !1",
        check: PropertyCheck::Custom(prop_pop_pc_target),
    },
    Property {
        name: "registers not in list unchanged",
        check: PropertyCheck::Custom(prop_pop_non_list_regs_unchanged),
    },
    Property {
        name: "SP += 4 * (popcount(list) + 1)",
        check: PropertyCheck::Custom(prop_pop_pc_sp),
    },
    Property {
        name: "inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
];

pub const POP_PC: InstructionSpec<CpuState> = InstructionSpec {
    name: "POP (Thumb-16, with PC)",
    encoding: Encoding {
        base: 0x0000_BD00,
        width: 2,
        operand_fields: PUSHPOP_FIELDS,
    },
    operands: POP_PC_OPERANDS,
    setup: setup_pop,
    execute: execute_thumb16,
    properties: POP_PC_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 67 — Thumb-16 LDM / STM (load/store multiple)
// ---------------------------------------------------------------------------
//
// Encoding: `1100 op Rn[2:0] register_list[7:0]` (op=0 STM, op=1 LDM).
// list ∈ 1..=255. Reuses the helpers (`iter_register_list`,
// `lower_count`, `derive_stack_word`, `seed_low_regs_from_salt`)
// defined for PUSH/POP above.
//
// LDM: for each i ∈ list, r[i] = memory[Rn + 4*lower_count(list, i)].
// If Rn ∉ list, Rn += 4*popcount(list); else writeback suppressed and
// r[Rn] ends up with the loaded word at Rn's slot.
//
// STM: for each i ∈ list (ascending), memory[Rn + 4*lower_count(list, i)]
// = r[i] (the iteration-time value — Rn writeback only happens after the
// loop, so when Rn ∈ list the *base* address is what gets stored at
// Rn's slot). Always writes back: Rn = base + 4*popcount(list).

const LDST_M_OP_RN: usize = 0;
const LDST_M_OP_LIST: usize = 1;
const LDST_M_OP_SEED: usize = 2;

const LDST_M_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "register_list",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const LDST_M_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "register_list",
        kind: OperandKind::Immediate { min: 1, max: 255 },
    },
    OperandDef {
        name: "seed_salt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const LDM_BASE_OFFSET: u32 = 0x2000;

fn setup_ldm(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[LDST_M_OP_RN] as usize;
    let salt = ops[LDST_M_OP_SEED] as u32;
    let base = state.reg.pc.wrapping_add(LDM_BASE_OFFSET);
    state.reg.r[rn] = base;
    for slot in 0..8u32 {
        let addr = base.wrapping_add(slot * 4);
        let value = derive_stack_word(salt, slot);
        bus.write32(&(), addr, value)
            .expect("setup_ldm: MockBus write32 inside the RAM window must succeed");
    }
}

fn prop_ldm_loaded_regs(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let list = ops[LDST_M_OP_LIST] as u8;
    let salt = ops[LDST_M_OP_SEED] as u32;
    for i in iter_register_list(list) {
        let slot = lower_count(list, i);
        let expected = derive_stack_word(salt, slot);
        if post.reg.r[i as usize] != expected {
            return Err(PropFailure::new(
                "LDM r[i] != memory[Rn + 4 * lower_count(list, i)]",
            ));
        }
    }
    Ok(())
}

fn prop_ldm_rn_writeback(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[LDST_M_OP_RN] as usize;
    let list = ops[LDST_M_OP_LIST] as u8;
    let salt = ops[LDST_M_OP_SEED] as u32;
    if list & (1u8 << rn) != 0 {
        let slot = lower_count(list, rn as u8);
        let expected = derive_stack_word(salt, slot);
        if post.reg.r[rn] != expected {
            return Err(PropFailure::new(
                "LDM Rn ∈ list: post.r[Rn] != loaded word at Rn's slot",
            ));
        }
    } else {
        let count = list.count_ones();
        let expected = pre.reg.r[rn].wrapping_add(4 * count);
        if post.reg.r[rn] != expected {
            return Err(PropFailure::new(
                "LDM Rn ∉ list: post.r[Rn] != pre.r[Rn] + 4 * popcount(list)",
            ));
        }
    }
    Ok(())
}

fn prop_ldm_other_regs_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[LDST_M_OP_RN] as usize;
    let list = ops[LDST_M_OP_LIST] as u8;
    for i in 0u8..8 {
        if i as usize == rn {
            continue;
        }
        if list & (1 << i) == 0 && pre.reg.r[i as usize] != post.reg.r[i as usize] {
            return Err(PropFailure::new(
                "LDM modified a register not in list and not Rn",
            ));
        }
    }
    Ok(())
}

const LDM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "loaded registers match memory[Rn + slot]",
        check: PropertyCheck::Custom(prop_ldm_loaded_regs),
    },
    Property {
        name: "Rn writeback (suppressed if Rn ∈ list)",
        check: PropertyCheck::Custom(prop_ldm_rn_writeback),
    },
    Property {
        name: "registers not in list and not Rn unchanged",
        check: PropertyCheck::Custom(prop_ldm_other_regs_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const LDM: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDM Rn!, list (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_C800,
        width: 2,
        operand_fields: LDST_M_FIELDS,
    },
    operands: LDST_M_OPERANDS,
    setup: setup_ldm,
    execute: execute_thumb16,
    properties: LDM_PROPERTIES,
};

// ===== STM =====

const STM_PRE_FILL_PATTERN: u32 = 0xDEAD_BEEF;

fn setup_stm(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[LDST_M_OP_RN] as usize;
    let salt = ops[LDST_M_OP_SEED] as u32;
    seed_low_regs_from_salt(state, salt);
    let base = state.reg.pc.wrapping_add(LDM_BASE_OFFSET);
    state.reg.r[rn] = base;
    for slot in 0..8u32 {
        let addr = base.wrapping_add(slot * 4);
        bus.write32(&(), addr, STM_PRE_FILL_PATTERN)
            .expect("setup_stm: MockBus write32 inside the RAM window must succeed");
    }
}

fn prop_stm_bus(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[LDST_M_OP_RN] as usize;
    let list = ops[LDST_M_OP_LIST] as u8;
    let base = pre.reg.r[rn];
    for i in iter_register_list(list) {
        let slot = lower_count(list, i);
        let addr = base.wrapping_add(4 * slot);
        let stored = post_bus.peek_u32(addr);
        let expected = pre.reg.r[i as usize];
        if stored != expected {
            return Err(PropFailure::new(
                "STM stored word at Rn + 4 * slot != pre.r[i]",
            ));
        }
    }
    Ok(())
}

fn prop_stm_rn_writeback(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[LDST_M_OP_RN] as usize;
    let list = ops[LDST_M_OP_LIST] as u8;
    let count = list.count_ones();
    let expected = pre.reg.r[rn].wrapping_add(4 * count);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STM post.r[Rn] != pre.r[Rn] + 4 * popcount(list) (writeback)",
        ))
    }
}

fn prop_stm_other_regs_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[LDST_M_OP_RN] as usize;
    for i in 0u8..8 {
        if i as usize == rn {
            continue;
        }
        if pre.reg.r[i as usize] != post.reg.r[i as usize] {
            return Err(PropFailure::new("STM modified a register other than Rn"));
        }
    }
    Ok(())
}

const STM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rn writeback: post.r[Rn] = pre.r[Rn] + 4 * popcount(list)",
        check: PropertyCheck::Custom(prop_stm_rn_writeback),
    },
    Property {
        name: "registers other than Rn unchanged",
        check: PropertyCheck::Custom(prop_stm_other_regs_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const STM_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + 4 * lower_count(list, i)] == pre.r[i] for each i ∈ list",
    check: prop_stm_bus,
}];

pub const STM: InstructionSpec<CpuState> = InstructionSpec {
    name: "STM Rn!, list (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_C000,
        width: 2,
        operand_fields: LDST_M_FIELDS,
    },
    operands: LDST_M_OPERANDS,
    setup: setup_stm,
    execute: execute_thumb16,
    properties: STM_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 68 — Thumb-16 Branch family (BX, BLX, B uncond, B<cond>)
// ---------------------------------------------------------------------------
//
// Direct branches that write PC unconditionally (or, for B<cond>, fall
// through to PC + 2 when the condition fails).  Encoding-identical
// between Cortex-M0+ and M33 — ported from soc/rp2040/src/isa_spec/branch.rs.
//
// | Mnemonic | Base   | Operation                                       |
// |----------|--------|-------------------------------------------------|
// | BX  Rm   | 0x4700 | PC = Rm & !1                                    |
// | BLX Rm   | 0x4780 | LR = (pre.PC + 2) | 1; PC = Rm & !1             |
// | B uncond | 0xE000 | PC = pre.PC + 4 + sign_extend(imm11, 11) * 2    |
// | B<cond>  | 0xD000 | taken: PC = pre.PC + 4 + sext(imm8) * 2,        |
// |          |        | else  : PC = pre.PC + 2                         |
//
// BX/BLX seed `Rm` so the OR-with-1 result avoids the EXC_RETURN range
// (upper 28 bits all-ones); `init_Rm_seed ∈ 0..=0x3FFF_FFFE`.

const BRANCH_RM_OP_RM: usize = 0;
const BRANCH_RM_OP_INIT: usize = 1;

const BX_FIELDS: &[OperandField] = &[OperandField {
    name: "Rm",
    bits: &[BitRange { lsb: 3, width: 4 }],
}];

const BX_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rm_seed",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0x3FFF_FFFE,
        },
    },
];

fn setup_bx_blx(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rm = ops[BRANCH_RM_OP_RM] as usize;
    let init_seed = ops[BRANCH_RM_OP_INIT] as u32;
    state.reg.r[rm] = init_seed | 1;
}

fn prop_bx_pc_target(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[BRANCH_RM_OP_RM] as usize;
    let expected = pre.reg.r[rm] & !1;
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BX PC != Rm & !1"))
    }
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

const BX_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC == Rm & !1",
        check: PropertyCheck::Custom(prop_bx_pc_target),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_branch_sp_both_banks_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
];

pub const BX: InstructionSpec<CpuState> = InstructionSpec {
    name: "BX (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_4700,
        width: 2,
        operand_fields: BX_FIELDS,
    },
    operands: BX_OPERANDS,
    setup: setup_bx_blx,
    execute: execute_thumb16,
    properties: BX_PROPERTIES,
};

fn prop_blx_lr(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    let expected = pre.reg.pc.wrapping_add(2) | 1;
    if post.reg.lr == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BLX LR != (pre.PC + 2) | 1"))
    }
}

fn prop_blx_pc_target(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rm = ops[BRANCH_RM_OP_RM] as usize;
    let expected = pre.reg.r[rm] & !1;
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BLX PC != Rm & !1"))
    }
}

const BLX_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC == Rm & !1",
        check: PropertyCheck::Custom(prop_blx_pc_target),
    },
    Property {
        name: "LR == (pre.PC + 2) | 1",
        check: PropertyCheck::Custom(prop_blx_lr),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_branch_sp_both_banks_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
];

pub const BLX: InstructionSpec<CpuState> = InstructionSpec {
    name: "BLX (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_4780,
        width: 2,
        operand_fields: BX_FIELDS,
    },
    operands: BX_OPERANDS,
    setup: setup_bx_blx,
    execute: execute_thumb16,
    properties: BLX_PROPERTIES,
};

// === B (unconditional, T2) ===

const B_UNCOND_OP_IMM11: usize = 0;

const B_UNCOND_FIELDS: &[OperandField] = &[OperandField {
    name: "imm11",
    bits: &[BitRange { lsb: 0, width: 11 }],
}];

const B_UNCOND_OPERANDS: &[OperandDef] = &[OperandDef {
    name: "imm11",
    kind: OperandKind::Immediate { min: 0, max: 0x7FF },
}];

fn setup_b_uncond(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn sign_extend_to_u32(value: u32, bits: u32) -> u32 {
    let shift = 32 - bits;
    (((value << shift) as i32) >> shift) as u32
}

fn prop_b_uncond_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let imm11 = ops[B_UNCOND_OP_IMM11] as u32;
    let offset = sign_extend_to_u32(imm11, 11) << 1;
    let expected = pre.reg.pc.wrapping_add(4).wrapping_add(offset);
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "B uncond PC != pre.PC + 4 + sign_extend(imm11, 11) * 2",
        ))
    }
}

const B_UNCOND_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC == pre.PC + 4 + sign_extend(imm11, 11) * 2",
        check: PropertyCheck::Custom(prop_b_uncond_pc),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_branch_sp_both_banks_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
];

pub const B_UNCOND: InstructionSpec<CpuState> = InstructionSpec {
    name: "B (Thumb-16, T2 unconditional)",
    encoding: Encoding {
        base: 0x0000_E000,
        width: 2,
        operand_fields: B_UNCOND_FIELDS,
    },
    operands: B_UNCOND_OPERANDS,
    setup: setup_b_uncond,
    execute: execute_thumb16,
    properties: B_UNCOND_PROPERTIES,
};

// === B<cond> (T1 conditional) ===

const B_COND_OP_COND: usize = 0;
const B_COND_OP_IMM8: usize = 1;
const B_COND_OP_INIT_N: usize = 2;
const B_COND_OP_INIT_Z: usize = 3;
const B_COND_OP_INIT_C: usize = 4;
const B_COND_OP_INIT_V: usize = 5;

const B_COND_FIELDS: &[OperandField] = &[
    OperandField {
        name: "cond",
        bits: &[BitRange { lsb: 8, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const B_COND_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "cond",
        kind: OperandKind::Immediate { min: 0, max: 13 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_N",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_Z",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_V",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_b_cond(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.apsr.n = ops[B_COND_OP_INIT_N] != 0;
    state.reg.apsr.z = ops[B_COND_OP_INIT_Z] != 0;
    state.reg.apsr.c = ops[B_COND_OP_INIT_C] != 0;
    state.reg.apsr.v = ops[B_COND_OP_INIT_V] != 0;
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

fn prop_b_cond_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let cond = ops[B_COND_OP_COND] as u8;
    let imm8 = ops[B_COND_OP_IMM8] as u32;
    let taken = eval_cond_b(cond, &pre.reg.apsr);
    let expected = if taken {
        let offset = sign_extend_to_u32(imm8, 8) << 1;
        pre.reg.pc.wrapping_add(4).wrapping_add(offset)
    } else {
        pre.reg.pc.wrapping_add(2)
    };
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "B<cond> PC mismatch (taken/not-taken target)",
        ))
    }
}

const B_COND_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC matches taken/not-taken target",
        check: PropertyCheck::Custom(prop_b_cond_pc),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_branch_sp_both_banks_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
];

pub const B_COND: InstructionSpec<CpuState> = InstructionSpec {
    name: "B<cond> (Thumb-16, T1)",
    encoding: Encoding {
        base: 0x0000_D000,
        width: 2,
        operand_fields: B_COND_FIELDS,
    },
    operands: B_COND_OPERANDS,
    setup: setup_b_cond,
    execute: execute_thumb16,
    properties: B_COND_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 69 — Thumb-2 (32-bit) memory / instruction barriers
// ---------------------------------------------------------------------------
//
// DSB / DMB / ISB share the encoding
// `1111 0011 1011 1111 1000 1111 op[3:0] option[3:0]`. ARMv8-M only
// defines option = 0xF (SY), so the option field is baked into the
// base instead of randomized — generating reserved values would teach
// the conformance suite that they are valid NOPs, which they are not.
//
// All three are NOPs in single-core RP2350 execution: every register,
// flag, and system field unchanged; PC advances by 4.

const BARRIER_FIELDS: &[OperandField] = &[];

const BARRIER_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "init_wfe_requested",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_sev_requested",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_primask",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

const BARRIER_OP_INIT_WFE: usize = 0;
const BARRIER_OP_INIT_SEV: usize = 1;
const BARRIER_OP_INIT_PRIMASK: usize = 2;

fn setup_barrier(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.wfe_requested = ops[BARRIER_OP_INIT_WFE] != 0;
    state.sev_requested = ops[BARRIER_OP_INIT_SEV] != 0;
    state.reg.primask = ops[BARRIER_OP_INIT_PRIMASK] != 0;
}

fn prop_barrier_no_state_change(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.r != post.reg.r {
        return Err(PropFailure::new("barrier must not modify any GPR"));
    }
    if pre.reg.sp_main != post.reg.sp_main || pre.reg.sp_process != post.reg.sp_process {
        return Err(PropFailure::new("barrier must not modify SP"));
    }
    if pre.reg.lr != post.reg.lr {
        return Err(PropFailure::new("barrier must not modify LR"));
    }
    if pre.wfe_requested != post.wfe_requested {
        return Err(PropFailure::new("barrier must not modify wfe_requested"));
    }
    if pre.sev_requested != post.sev_requested {
        return Err(PropFailure::new("barrier must not modify sev_requested"));
    }
    if pre.reg.primask != post.reg.primask {
        return Err(PropFailure::new("barrier must not modify PRIMASK"));
    }
    Ok(())
}

const BARRIER_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs/SP/LR/system state unchanged",
        check: PropertyCheck::Custom(prop_barrier_no_state_change),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const DSB: InstructionSpec<CpuState> = InstructionSpec {
    name: "DSB (Thumb-2)",
    encoding: Encoding {
        base: 0x8F4F_F3BF,
        width: 4,
        operand_fields: BARRIER_FIELDS,
    },
    operands: BARRIER_OPERANDS,
    setup: setup_barrier,
    execute: execute_thumb16,
    properties: BARRIER_PROPERTIES,
};

pub const DMB: InstructionSpec<CpuState> = InstructionSpec {
    name: "DMB (Thumb-2)",
    encoding: Encoding {
        base: 0x8F5F_F3BF,
        width: 4,
        operand_fields: BARRIER_FIELDS,
    },
    operands: BARRIER_OPERANDS,
    setup: setup_barrier,
    execute: execute_thumb16,
    properties: BARRIER_PROPERTIES,
};

pub const ISB: InstructionSpec<CpuState> = InstructionSpec {
    name: "ISB (Thumb-2)",
    encoding: Encoding {
        base: 0x8F6F_F3BF,
        width: 4,
        operand_fields: BARRIER_FIELDS,
    },
    operands: BARRIER_OPERANDS,
    setup: setup_barrier,
    execute: execute_thumb16,
    properties: BARRIER_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 70 — Thumb-16 high register operations (ADD/CMP/MOV high)
// ---------------------------------------------------------------------------
//
// `010001 op[1:0] D Rm[3:0] Rd_low[2:0]`. Encoding-identical between
// Cortex-M0+ and M33; ported from soc/rp2040/src/isa_spec/high_reg.rs.
//
// Operand fields restrict Rd / Rn / Rm to r0..=r12 to keep PC-write
// (branch) and SP/LR-bank routing out of scope.

const HIGH_REG_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 7, width: 1 }, BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 4 }],
    },
];

const HIGH_REG_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rd",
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

fn prop_add_high_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rm = ops[1] as usize;
    let expected = pre.reg.r[rd].wrapping_add(pre.reg.r[rm]);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADD (high) Rd != Rd + Rm"))
    }
}

fn prop_high_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rm = ops[1] as usize;
    if rd == rm {
        return Ok(());
    }
    if post.reg.r[rm] == pre.reg.r[rm] {
        Ok(())
    } else {
        Err(PropFailure::new("Rm must not change (high reg, Rd != Rm)"))
    }
}

const ADD_HIGH_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rd + Rm",
        check: PropertyCheck::Custom(prop_add_high_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_high_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const ADD_REG_HIGH: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD (high register)",
    encoding: Encoding {
        base: 0x0000_4400,
        width: 2,
        operand_fields: HIGH_REG_FIELDS,
    },
    operands: HIGH_REG_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: ADD_HIGH_PROPERTIES,
};

fn prop_cmp_high_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("CMP (high) N flag mismatch"))
    }
}

fn prop_cmp_high_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("CMP (high) Z flag mismatch"))
    }
}

fn prop_cmp_high_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new("CMP (high) C flag mismatch"))
    }
}

fn prop_cmp_high_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rn], !pre.reg.r[rm], true);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("CMP (high) V flag mismatch"))
    }
}

const CMP_HIGH_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "N flag matches Rn - Rm",
        check: PropertyCheck::Custom(prop_cmp_high_flag_n),
    },
    Property {
        name: "Z flag matches Rn - Rm",
        check: PropertyCheck::Custom(prop_cmp_high_flag_z),
    },
    Property {
        name: "C flag matches Rn - Rm",
        check: PropertyCheck::Custom(prop_cmp_high_flag_c),
    },
    Property {
        name: "V flag matches Rn - Rm",
        check: PropertyCheck::Custom(prop_cmp_high_flag_v),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const CMP_REG_HIGH: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP (high register)",
    encoding: Encoding {
        base: 0x0000_4500,
        width: 2,
        operand_fields: HIGH_REG_FIELDS,
    },
    operands: HIGH_REG_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: CMP_HIGH_PROPERTIES,
};

fn prop_mov_high_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rm = ops[1] as usize;
    if post.reg.r[rd] == pre.reg.r[rm] {
        Ok(())
    } else {
        Err(PropFailure::new("MOV (high) Rd != Rm"))
    }
}

const MOV_HIGH_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rm",
        check: PropertyCheck::Custom(prop_mov_high_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_high_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const MOV_REG_HIGH: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOV (high register)",
    encoding: Encoding {
        base: 0x0000_4600,
        width: 2,
        operand_fields: HIGH_REG_FIELDS,
    },
    operands: HIGH_REG_OPERANDS,
    setup: setup_reg2,
    execute: execute_thumb16,
    properties: MOV_HIGH_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 71 — Thumb-16 SP-relative / PC-relative ADR family (5 specs)
// ---------------------------------------------------------------------------
//
// | Mnemonic     | Base   | Operation                                   |
// |--------------|--------|---------------------------------------------|
// | ADR          | 0xA000 | Rd = Align(PC + 4, 4) + imm8 * 4            |
// | ADD_SP_IMM8  | 0xA800 | Rd = SP + imm8 * 4                          |
// | ADJUST_SP_ADD| 0xB000 | SP = SP + imm7 * 4                          |
// | ADJUST_SP_SUB| 0xB080 | SP = SP - imm7 * 4                          |
// | STR_SP_IMM8  | 0x9000 | memory[SP + imm8 * 4] = Rt                  |
//
// Encoding-identical between Cortex-M0+ and M33; ported verbatim from
// soc/rp2040/src/isa_spec/sp_relative.rs. Reuses the existing
// prop_branch_sp_both_banks_unchanged / prop_branch_all_gpr_unchanged /
// prop_inactive_sp_unchanged helpers introduced for branch and stack
// ports earlier in this Phase.

const ADR_OP_RD: usize = 0;
const ADR_OP_IMM8: usize = 1;

const ADR_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const ADR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

fn setup_noop_sp_rel(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_adr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[ADR_OP_RD] as usize;
    let imm8 = ops[ADR_OP_IMM8] as u32;
    let expected = pre.reg.literal_base_pc().wrapping_add(imm8 * 4);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADR Rd != Align(PC + 4, 4) + imm8 * 4"))
    }
}

const ADR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Align(PC + 4, 4) + imm8 * 4",
        check: PropertyCheck::Custom(prop_adr_result),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_branch_sp_both_banks_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const ADR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADR (Thumb-16, T1)",
    encoding: Encoding {
        base: 0x0000_A000,
        width: 2,
        operand_fields: ADR_FIELDS,
    },
    operands: ADR_OPERANDS,
    setup: setup_noop_sp_rel,
    execute: execute_thumb16,
    properties: ADR_PROPERTIES,
};

fn prop_add_sp_imm_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let expected = pre.reg.sp().wrapping_add(imm8 * 4);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADD Rd, SP, #imm8 result mismatch"))
    }
}

const ADD_SP_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == SP + imm8 * 4",
        check: PropertyCheck::Custom(prop_add_sp_imm_result),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_branch_sp_both_banks_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const ADD_SP_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD Rd, SP, #imm8 (Thumb-16, T1)",
    encoding: Encoding {
        base: 0x0000_A800,
        width: 2,
        operand_fields: ADR_FIELDS,
    },
    operands: ADR_OPERANDS,
    setup: setup_noop_sp_rel,
    execute: execute_thumb16,
    properties: ADD_SP_IMM8_PROPERTIES,
};

const ADJUST_SP_IMM7: usize = 0;

const ADJUST_SP_FIELDS: &[OperandField] = &[OperandField {
    name: "imm7",
    bits: &[BitRange { lsb: 0, width: 7 }],
}];

const ADJUST_SP_OPERANDS: &[OperandDef] = &[OperandDef {
    name: "imm7",
    kind: OperandKind::Immediate { min: 0, max: 127 },
}];

const ADJUST_SP_BASE_OFFSET: u32 = 0x2000;

fn setup_adjust_sp(state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {
    let new_sp = state.reg.pc.wrapping_add(ADJUST_SP_BASE_OFFSET);
    state.reg.set_sp(new_sp);
}

fn prop_adjust_sp_add_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let imm7 = ops[ADJUST_SP_IMM7] as u32;
    let expected = pre.reg.sp().wrapping_add(imm7 * 4);
    if post.reg.sp() == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADD SP, #imm7 result mismatch"))
    }
}

fn prop_adjust_sp_sub_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let imm7 = ops[ADJUST_SP_IMM7] as u32;
    let expected = pre.reg.sp().wrapping_sub(imm7 * 4);
    if post.reg.sp() == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUB SP, #imm7 result mismatch"))
    }
}

const ADJUST_SP_ADD_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "SP == pre.SP + imm7 * 4",
        check: PropertyCheck::Custom(prop_adjust_sp_add_result),
    },
    Property {
        name: "Inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
    },
    Property {
        name: "r0..r12 unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

const ADJUST_SP_SUB_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "SP == pre.SP - imm7 * 4",
        check: PropertyCheck::Custom(prop_adjust_sp_sub_result),
    },
    Property {
        name: "Inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
    },
    Property {
        name: "r0..r12 unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const ADJUST_SP_ADD: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD SP, #imm7 (Thumb-16, T2)",
    encoding: Encoding {
        base: 0x0000_B000,
        width: 2,
        operand_fields: ADJUST_SP_FIELDS,
    },
    operands: ADJUST_SP_OPERANDS,
    setup: setup_adjust_sp,
    execute: execute_thumb16,
    properties: ADJUST_SP_ADD_PROPERTIES,
};

pub const ADJUST_SP_SUB: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB SP, #imm7 (Thumb-16, T1)",
    encoding: Encoding {
        base: 0x0000_B080,
        width: 2,
        operand_fields: ADJUST_SP_FIELDS,
    },
    operands: ADJUST_SP_OPERANDS,
    setup: setup_adjust_sp,
    execute: execute_thumb16,
    properties: ADJUST_SP_SUB_PROPERTIES,
};

const STR_SP_OP_RT: usize = 0;
const STR_SP_OP_IMM8: usize = 1;
const STR_SP_OP_INIT_RT: usize = 2;

const STR_SP_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const STR_SP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STR_SP_BASE_OFFSET: u32 = 0x2000;

fn setup_str_sp(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[STR_SP_OP_RT] as usize;
    let init_rt = ops[STR_SP_OP_INIT_RT] as u32;
    state.reg.r[rt] = init_rt;
    let new_sp = state.reg.pc.wrapping_add(STR_SP_BASE_OFFSET);
    state.reg.set_sp(new_sp);
}

fn prop_str_sp_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let imm8 = ops[STR_SP_OP_IMM8] as u32;
    let init_rt = ops[STR_SP_OP_INIT_RT] as u32;
    let addr = pre.reg.sp().wrapping_add(imm8 * 4);
    let actual = post_bus.peek_u32(addr);
    if actual == init_rt {
        Ok(())
    } else {
        Err(PropFailure::new("STR Rt, [SP, #imm8] memory != init_Rt"))
    }
}

const STR_SP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_branch_sp_both_banks_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const STR_SP_IMM8_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[SP + imm8 * 4] == Rt",
    check: prop_str_sp_mem_written,
}];

pub const STR_SP_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR Rt, [SP, #imm8] (Thumb-16, T2)",
    encoding: Encoding {
        base: 0x0000_9000,
        width: 2,
        operand_fields: STR_SP_FIELDS,
    },
    operands: STR_SP_OPERANDS,
    setup: setup_str_sp,
    execute: execute_thumb16,
    properties: STR_SP_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 72 — Thumb-16 word load/store immediate (4 specs)
// ---------------------------------------------------------------------------
//
// | Mnemonic    | Base   | Operation                                       |
// |-------------|--------|-------------------------------------------------|
// | LDR_IMM5    | 0x6800 | Rt = memory[Rn + imm5*4]                        |
// | STR_IMM5    | 0x6000 | memory[Rn + imm5*4] = Rt                        |
// | LDR_LITERAL | 0x4800 | Rt = memory[Align(PC+4, 4) + imm8*4]            |
// | LDR_SP_IMM8 | 0x9800 | Rt = memory[SP + imm8*4]                        |
//
// Encoding-identical between Cortex-M0+ and M33; ported verbatim from
// soc/rp2040/src/isa_spec/load_store_imm.rs.

const LDR_IMM5_OP_RT: usize = 0;
const LDR_IMM5_OP_RN: usize = 1;
const LDR_IMM5_OP_IMM5: usize = 2;
const LDR_IMM5_OP_INIT_MEM: usize = 3;

const LDR_IMM5_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldr_imm5(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[LDR_IMM5_OP_RN] as usize;
    let imm5 = ops[LDR_IMM5_OP_IMM5] as u32;
    let init_mem_value = ops[LDR_IMM5_OP_INIT_MEM] as u32;
    let rn_base = state.reg.pc.wrapping_add(LDR_IMM5_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let effective_addr = rn_base.wrapping_add(imm5 * 4);
    bus.write32(&(), effective_addr, init_mem_value)
        .expect("setup_ldr_imm5: MockBus write32 inside the RAM window must succeed");
}

fn prop_ldr_imm5_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[LDR_IMM5_OP_RT] as usize;
    let init_mem_value = ops[LDR_IMM5_OP_INIT_MEM] as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new("LDR imm5 Rt != memory[Rn + imm5*4]"))
    }
}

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
        check: PropertyCheck::Custom(prop_ldr_imm5_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldr_imm5_rn_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const LDR_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, imm5)",
    encoding: LDR_IMM5_ENCODING,
    operands: LDR_IMM5_OPERANDS,
    setup: setup_ldr_imm5,
    execute: execute_thumb16,
    properties: LDR_IMM5_PROPERTIES,
};

// ===== STR_IMM5 =====

const STR_IMM5_RN_BASE_OFFSET: u32 = 0x1000;
const STR_IMM5_OP_RT: usize = 0;
const STR_IMM5_OP_RN: usize = 1;
const STR_IMM5_OP_IMM5: usize = 2;
const STR_IMM5_OP_INIT_RT: usize = 3;

fn setup_str_imm5(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[STR_IMM5_OP_RT] as usize;
    let rn = ops[STR_IMM5_OP_RN] as usize;
    let init_rt = ops[STR_IMM5_OP_INIT_RT] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(STR_IMM5_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
}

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
        Err(PropFailure::new("STR imm5 memory[Rn + imm5*4] != Rt"))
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
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const STR_IMM5_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + imm5*4] == Rt",
    check: prop_str_imm5_mem_written,
}];

pub const STR_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR (Thumb-16, imm5)",
    encoding: STR_IMM5_ENCODING,
    operands: STR_IMM5_OPERANDS,
    setup: setup_str_imm5,
    execute: execute_thumb16,
    properties: STR_IMM5_PROPERTIES,
};

// ===== LDR_LITERAL =====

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

const LDR_PC_SP_OP_RT: usize = 0;
const LDR_PC_SP_OP_IMM8: usize = 1;
const LDR_PC_SP_OP_INIT_MEM: usize = 2;

fn setup_ldr_literal(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm8 = ops[LDR_PC_SP_OP_IMM8] as u32;
    let init_mem_value = ops[LDR_PC_SP_OP_INIT_MEM] as u32;
    let base_pc = state.reg.pc.wrapping_add(4) & !3;
    let effective_addr = base_pc.wrapping_add(imm8 * 4);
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

const LDR_LITERAL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Align(PC+4,4) + imm8*4]",
        check: PropertyCheck::Custom(prop_ldr_literal_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const LDR_LITERAL: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, literal)",
    encoding: Encoding {
        base: 0x0000_4800,
        width: 2,
        operand_fields: LDR_PC_SP_FIELDS,
    },
    operands: LDR_PC_SP_OPERANDS,
    setup: setup_ldr_literal,
    execute: execute_thumb16,
    properties: LDR_LITERAL_PROPERTIES,
};

// ===== LDR_SP_IMM8 =====

const LDR_SP_BASE_OFFSET: u32 = 0x2000;

fn setup_ldr_sp_imm8(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm8 = ops[LDR_PC_SP_OP_IMM8] as u32;
    let init_mem_value = ops[LDR_PC_SP_OP_INIT_MEM] as u32;
    let sp_base = state.reg.pc.wrapping_add(LDR_SP_BASE_OFFSET);
    state.reg.set_sp(sp_base);
    let effective_addr = sp_base.wrapping_add(imm8 * 4);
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

const LDR_SP_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[SP + imm8*4]",
        check: PropertyCheck::Custom(prop_ldr_sp_result),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_ldr_sp_sp_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const LDR_SP_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, SP+imm8)",
    encoding: Encoding {
        base: 0x0000_9800,
        width: 2,
        operand_fields: LDR_PC_SP_FIELDS,
    },
    operands: LDR_PC_SP_OPERANDS,
    setup: setup_ldr_sp_imm8,
    execute: execute_thumb16,
    properties: LDR_SP_IMM8_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 73 — Thumb-16 byte/halfword load/store immediate (4 specs)
// ---------------------------------------------------------------------------
//
// | Mnemonic | Base   | Scaling | Width  |
// |----------|--------|---------|--------|
// | LDRB     | 0x7800 | ×1     | 1 byte |
// | STRB     | 0x7000 | ×1     | 1 byte |
// | LDRH     | 0x8800 | ×2     | 2 bytes|
// | STRH     | 0x8000 | ×2     | 2 bytes|
//
// Encoding-identical between Cortex-M0+ and M33; ported from
// soc/rp2040/src/isa_spec/load_store_imm.rs.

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

const BH_OP_RT: usize = 0;
const BH_OP_RN: usize = 1;
const BH_OP_IMM5: usize = 2;
const BH_OP_ENV: usize = 3;

const BH_RN_BASE_OFFSET: u32 = 0x1000;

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

// ===== LDRB Rt, [Rn, #imm5] =====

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
    let init_mem = ops[BH_OP_ENV] as u32;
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
        check: PropertyCheck::Custom(prop_ldrb_result),
    },
    Property {
        name: "Rn unchanged (unless Rt==Rn)",
        check: PropertyCheck::Custom(prop_bh_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

// ===== STRB Rt, [Rn, #imm5] =====

fn setup_strb_imm5(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    let init_rt = ops[BH_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(BH_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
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
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

// ===== LDRH Rt, [Rn, #imm5] =====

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
    let init_mem = ops[BH_OP_ENV] as u32;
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
        check: PropertyCheck::Custom(prop_ldrh_result),
    },
    Property {
        name: "Rn unchanged (unless Rt==Rn)",
        check: PropertyCheck::Custom(prop_bh_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

// ===== STRH Rt, [Rn, #imm5] =====

fn setup_strh_imm5(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    let init_rt = ops[BH_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(BH_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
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
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
// ---------------------------------------------------------------------------
// Phase S-2 Step 74 — Thumb-16 Load/Store register form (8 specs)
// ---------------------------------------------------------------------------
//
// All eight share encoding `0101 op2[2:0] Rm[2:0] Rn[2:0] Rt[2:0]`:
//
// | op2 | Mnemonic | Base   | Width | Sign-ext |
// |-----|----------|--------|-------|----------|
// | 000 | STR_REG  | 0x5000 | 4 B   | n/a      |
// | 001 | STRH_REG | 0x5200 | 2 B   | n/a      |
// | 010 | STRB_REG | 0x5400 | 1 B   | n/a      |
// | 011 | LDRSB_REG| 0x5600 | 1 B   | sign     |
// | 100 | LDR_REG  | 0x5800 | 4 B   | zero     |
// | 101 | LDRH_REG | 0x5A00 | 2 B   | zero     |
// | 110 | LDRB_REG | 0x5C00 | 1 B   | zero     |
// | 111 | LDRSH_REG| 0x5E00 | 2 B   | sign     |
//
// Encoding-identical between Cortex-M0+ and M33; ported from
// soc/rp2040/src/isa_spec/load_store_reg.rs. Effective address is
// Rn + Rm (no scaling). The setup_ldst_reg_address helper handles
// the Rn == Rm aliasing case by placing the shared register at
// (pc >> 1) + offset so 2 * value lands inside the runner window
// with the correct alignment.

const LDST_REG_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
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

const REG_OP_RT: usize = 0;
const REG_OP_RN: usize = 1;
const REG_OP_RM: usize = 2;
const REG_OP_RM_IDX: usize = 3;
const REG_OP_ENV: usize = 4;

const REG_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldst_reg_address(state: &mut CpuState, ops: &[u64], width_align: u32) -> u32 {
    let rn = ops[REG_OP_RN] as usize;
    let rm = ops[REG_OP_RM] as usize;
    let rm_idx = ops[REG_OP_RM_IDX] as u32;

    if rn == rm {
        let half_offset = 0x400 + (width_align >> 1);
        let v = (state.reg.pc >> 1).wrapping_add(half_offset);
        state.reg.r[rn] = v;
        v.wrapping_mul(2)
    } else {
        let rn_base = state.reg.pc.wrapping_add(REG_RN_BASE_OFFSET);
        let rm_value = rm_idx * width_align.max(1);
        state.reg.r[rn] = rn_base;
        state.reg.r[rm] = rm_value;
        rn_base.wrapping_add(rm_value)
    }
}

const LDST_REG_OPERANDS_LOAD: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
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
        name: "rm_value_index",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const LDST_REG_OPERANDS_STORE: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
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
        name: "rm_value_index",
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

fn prop_reg_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rn = ops[REG_OP_RN] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "Rn must not change (load/store register form)",
        ))
    }
}

fn prop_reg_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rm = ops[REG_OP_RM] as usize;
    if rt == rm {
        return Ok(());
    }
    if post.reg.r[rm] == pre.reg.r[rm] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "Rm must not change (load/store register form)",
        ))
    }
}

// ===== LDR_REG =====

fn setup_ldr_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u32;
    let addr = setup_ldst_reg_address(state, ops, 4);
    bus.write32(&(), addr, init_mem_value)
        .expect("setup_ldr_reg: MockBus write32 must succeed");
}

fn prop_ldr_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new("LDR reg Rt != memory[Rn + Rm]"))
    }
}

const LDR_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Rn + Rm]",
        check: PropertyCheck::Custom(prop_ldr_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const LDR_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5800,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldr_reg,
    execute: execute_thumb16,
    properties: LDR_REG_PROPERTIES,
};

// ===== STR_REG =====

fn setup_str_reg(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[REG_OP_RT] as usize;
    let init_rt = ops[REG_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    setup_ldst_reg_address(state, ops, 4);
}

fn prop_str_reg_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rn = ops[REG_OP_RN] as usize;
    let rm = ops[REG_OP_RM] as usize;
    if rt == rn || rt == rm {
        return Ok(());
    }
    let addr = pre.reg.r[rn].wrapping_add(pre.reg.r[rm]);
    let init_rt = ops[REG_OP_ENV] as u32;
    let actual = post_bus.peek_u32(addr);
    if actual == init_rt {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR reg memory[Rn + Rm] != init_Rt (non-aliased case)",
        ))
    }
}

const STR_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "Rm unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 2 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const STR_REG_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + Rm] == Rt",
    check: prop_str_reg_mem_written,
}];

pub const STR_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5000,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_STORE,
    setup: setup_str_reg,
    execute: execute_thumb16,
    properties: STR_REG_PROPERTIES,
};

// ===== LDRH_REG =====

fn setup_ldrh_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u16;
    let addr = setup_ldst_reg_address(state, ops, 2);
    bus.write16(&(), addr, init_mem_value)
        .expect("setup_ldrh_reg: MockBus write16 must succeed");
}

fn prop_ldrh_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u16 as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH reg Rt != zero_extend(memory_halfword)",
        ))
    }
}

const LDRH_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory[Rn + Rm])",
        check: PropertyCheck::Custom(prop_ldrh_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const LDRH_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5A00,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldrh_reg,
    execute: execute_thumb16,
    properties: LDRH_REG_PROPERTIES,
};

// ===== STRH_REG =====

fn setup_strh_reg(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[REG_OP_RT] as usize;
    let init_rt = ops[REG_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    setup_ldst_reg_address(state, ops, 2);
}

fn prop_strh_reg_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rn = ops[REG_OP_RN] as usize;
    let rm = ops[REG_OP_RM] as usize;
    if rt == rn || rt == rm {
        return Ok(());
    }
    let addr = pre.reg.r[rn].wrapping_add(pre.reg.r[rm]);
    let init_rt = ops[REG_OP_ENV] as u32;
    let expected = init_rt as u16;
    let actual = post_bus.peek_u16(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH reg memory[Rn + Rm] != init_Rt[15:0]",
        ))
    }
}

const STRH_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "Rm unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 2 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const STRH_REG_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + Rm] == Rt[15:0]",
    check: prop_strh_reg_mem_written,
}];

pub const STRH_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5200,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_STORE,
    setup: setup_strh_reg,
    execute: execute_thumb16,
    properties: STRH_REG_PROPERTIES,
};

// ===== LDRB_REG =====

fn setup_ldrb_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u8;
    let addr = setup_ldst_reg_address(state, ops, 1);
    bus.write8(&(), addr, init_mem_value)
        .expect("setup_ldrb_reg: MockBus write8 must succeed");
}

fn prop_ldrb_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u8 as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new("LDRB reg Rt != zero_extend(memory_byte)"))
    }
}

const LDRB_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory[Rn + Rm])",
        check: PropertyCheck::Custom(prop_ldrb_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const LDRB_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5C00,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldrb_reg,
    execute: execute_thumb16,
    properties: LDRB_REG_PROPERTIES,
};

// ===== STRB_REG =====

fn setup_strb_reg(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[REG_OP_RT] as usize;
    let init_rt = ops[REG_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    setup_ldst_reg_address(state, ops, 1);
}

fn prop_strb_reg_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rn = ops[REG_OP_RN] as usize;
    let rm = ops[REG_OP_RM] as usize;
    if rt == rn || rt == rm {
        return Ok(());
    }
    let addr = pre.reg.r[rn].wrapping_add(pre.reg.r[rm]);
    let init_rt = ops[REG_OP_ENV] as u32;
    let expected = init_rt as u8;
    let actual = post_bus.peek_u8(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRB reg memory[Rn + Rm] != init_Rt[7:0]"))
    }
}

const STRB_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "Rm unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 2 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const STRB_REG_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + Rm] == Rt[7:0]",
    check: prop_strb_reg_mem_written,
}];

pub const STRB_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5400,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_STORE,
    setup: setup_strb_reg,
    execute: execute_thumb16,
    properties: STRB_REG_PROPERTIES,
};

// ===== LDRSB_REG =====

fn setup_ldrsb_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u8;
    let addr = setup_ldst_reg_address(state, ops, 1);
    bus.write8(&(), addr, init_mem_value)
        .expect("setup_ldrsb_reg: MockBus write8 must succeed");
}

fn prop_ldrsb_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u8 as i8 as i32 as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new("LDRSB reg Rt != sign_extend(memory_byte)"))
    }
}

const LDRSB_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory[Rn + Rm])",
        check: PropertyCheck::Custom(prop_ldrsb_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const LDRSB_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5600,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldrsb_reg,
    execute: execute_thumb16,
    properties: LDRSB_REG_PROPERTIES,
};

// ===== LDRSH_REG =====

fn setup_ldrsh_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u16;
    let addr = setup_ldst_reg_address(state, ops, 2);
    bus.write16(&(), addr, init_mem_value)
        .expect("setup_ldrsh_reg: MockBus write16 must succeed");
}

fn prop_ldrsh_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u16 as i16 as i32 as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH reg Rt != sign_extend(memory_halfword)",
        ))
    }
}

const LDRSH_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory[Rn + Rm])",
        check: PropertyCheck::Custom(prop_ldrsh_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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

pub const LDRSH_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5E00,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldrsh_reg,
    execute: execute_thumb16,
    properties: LDRSH_REG_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 75 — Thumb-16 immediate-form shifts (LSLS/LSRS/ASRS imm5)
// ---------------------------------------------------------------------------
//
// | Mnemonic   | Base   | Encoding `00xxx imm5[5] Rm[3] Rd[3]`        |
// |------------|--------|---------------------------------------------|
// | LSLS_IMM5  | 0x0000 | imm5==0 means "no shift" (C preserved)      |
// | LSRS_IMM5  | 0x0800 | imm5==0 means shift by 32                   |
// | ASRS_IMM5  | 0x1000 | imm5==0 means shift by 32 (sign-extending)  |
//
// Encoding-identical between Cortex-M0+ and M33; ported from
// soc/rp2040/src/isa_spec/shift_add_imm.rs.

fn setup_shift_imm5_src(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let src = ops[1] as usize;
    state.reg.r[src] = ops[3] as u32;
}

const SHIFT_IMM5_OPERAND_FIELDS: &[OperandField] = &[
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
];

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

#[inline]
fn lsr_asr_imm5_effective_shift(imm5: u32) -> u32 {
    if imm5 == 0 { 32 } else { imm5 }
}

// ===== LSLS Rd, Rm, #imm5 =====

const LSLS_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == LSL(Rm, imm5)",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                let rm = ops[1] as usize;
                let imm5 = ops[2] as u32;
                let (result, _) = lsl_c_u32(pre.reg.r[rm], imm5);
                result as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let rm = ops[1] as usize;
                let imm5 = ops[2] as u32;
                let (result, _) = lsl_c_u32(pre.reg.r[rm], imm5);
                let (n, _) = nz_u32(result);
                n
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let rm = ops[1] as usize;
                let imm5 = ops[2] as u32;
                let (result, _) = lsl_c_u32(pre.reg.r[rm], imm5);
                let (_, z) = nz_u32(result);
                z
            },
        },
    },
    Property {
        name: "C == shifter_carry (preserved when imm5=0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                let rm = ops[1] as usize;
                let imm5 = ops[2] as u32;
                let (_, c_opt) = lsl_c_u32(pre.reg.r[rm], imm5);
                c_opt.unwrap_or(pre.reg.apsr.c)
            },
        },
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

pub const LSLS_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "LSLS (Thumb-16, immediate)",
    encoding: Encoding {
        base: 0x0000_0000,
        width: 2,
        operand_fields: SHIFT_IMM5_OPERAND_FIELDS,
    },
    operands: SHIFT_IMM5_OPERANDS,
    setup: setup_shift_imm5_src,
    execute: execute_thumb16,
    properties: LSLS_IMM5_PROPERTIES,
};

// ===== LSRS Rd, Rm, #imm5 =====

const LSRS_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == LSR(Rm, imm5 or 32)",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                let rm = ops[1] as usize;
                let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
                let (result, _) = lsr_c_u32(pre.reg.r[rm], shift);
                result as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let rm = ops[1] as usize;
                let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
                let (result, _) = lsr_c_u32(pre.reg.r[rm], shift);
                let (n, _) = nz_u32(result);
                n
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let rm = ops[1] as usize;
                let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
                let (result, _) = lsr_c_u32(pre.reg.r[rm], shift);
                let (_, z) = nz_u32(result);
                z
            },
        },
    },
    Property {
        name: "C == shifter_carry",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                let rm = ops[1] as usize;
                let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
                let (_, c_opt) = lsr_c_u32(pre.reg.r[rm], shift);
                c_opt.unwrap_or(pre.reg.apsr.c)
            },
        },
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

pub const LSRS_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "LSRS (Thumb-16, immediate)",
    encoding: Encoding {
        base: 0x0000_0800,
        width: 2,
        operand_fields: SHIFT_IMM5_OPERAND_FIELDS,
    },
    operands: SHIFT_IMM5_OPERANDS,
    setup: setup_shift_imm5_src,
    execute: execute_thumb16,
    properties: LSRS_IMM5_PROPERTIES,
};

// ===== ASRS Rd, Rm, #imm5 =====

const ASRS_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == ASR(Rm, imm5 or 32)",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                let rm = ops[1] as usize;
                let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
                let (result, _) = asr_c_u32(pre.reg.r[rm], shift);
                result as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let rm = ops[1] as usize;
                let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
                let (result, _) = asr_c_u32(pre.reg.r[rm], shift);
                let (n, _) = nz_u32(result);
                n
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let rm = ops[1] as usize;
                let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
                let (result, _) = asr_c_u32(pre.reg.r[rm], shift);
                let (_, z) = nz_u32(result);
                z
            },
        },
    },
    Property {
        name: "C == shifter_carry",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                let rm = ops[1] as usize;
                let shift = lsr_asr_imm5_effective_shift(ops[2] as u32);
                let (_, c_opt) = asr_c_u32(pre.reg.r[rm], shift);
                c_opt.unwrap_or(pre.reg.apsr.c)
            },
        },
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

pub const ASRS_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "ASRS (Thumb-16, immediate)",
    encoding: Encoding {
        base: 0x0000_1000,
        width: 2,
        operand_fields: SHIFT_IMM5_OPERAND_FIELDS,
    },
    operands: SHIFT_IMM5_OPERANDS,
    setup: setup_shift_imm5_src,
    execute: execute_thumb16,
    properties: ASRS_IMM5_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 76 — RSBS / CMN (2 specs)
// ---------------------------------------------------------------------------
//
// | Mnemonic | Base   | Operation                                     |
// |----------|--------|-----------------------------------------------|
// | RSBS     | 0x4240 | Rd = 0 - Rn  (= -Rn). All 4 flags updated.   |
// | CMN      | 0x42C0 | Flag-only add: NZCV from AddWithCarry(Rn,Rm,0)|
//
// Encoding-identical between Cortex-M0+ and M33; ported from
// soc/rp2040/src/isa_spec/{arith_reg,compare_reg}.rs.

// ===== Operand layouts =====

// CMN uses Rn[2:0] + Rm[5:3] (same as CMP_REG / TST), 4 ops [Rn, Rm, init_Rn, init_Rm].
const CMN_OPERAND_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
];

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

// RSBS uses Rd[2:0] + Rn[5:3] (dest-only), 3 ops [Rd, Rn, init_Rn].
const RSBS_OPERAND_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
];

const RSBS_OPERANDS: &[OperandDef] = &[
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

// CMN setup: seed Rn (ops[2]) and Rm (ops[3]).
fn setup_cmn(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    let rm = ops[1] as usize;
    state.reg.r[rn] = ops[2] as u32;
    state.reg.r[rm] = ops[3] as u32;
}

// RSBS setup: seed Rn only (ops[2]).
fn setup_rsbs(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[2] as u32;
}

// ===== CMN =====

const CMN_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn + Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    false,
                );
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (Rn + Rm == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    false,
                );
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C == unsigned_carry(Rn + Rm)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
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
                    pre.reg.r[ops[0] as usize],
                    pre.reg.r[ops[1] as usize],
                    false,
                )
                .2
            },
        },
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const CMN: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN (Thumb-16, 2-register)",
    encoding: Encoding {
        base: 0x0000_42C0,
        width: 2,
        operand_fields: CMN_OPERAND_FIELDS,
    },
    operands: CMN_OPERANDS,
    setup: setup_cmn,
    execute: execute_thumb16,
    properties: CMN_PROPERTIES,
};

// ===== RSBS =====

const RSBS_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == 0 - Rn",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(!pre.reg.r[ops[1] as usize], 0, true);
                r as u64
            },
        },
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_N,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(!pre.reg.r[ops[1] as usize], 0, true);
                nz_u32(r).0
            },
        },
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_Z,
            expected: |pre: &CpuState, ops: &[u64]| {
                let (r, _, _) = add_with_carry_u32(!pre.reg.r[ops[1] as usize], 0, true);
                nz_u32(r).1
            },
        },
    },
    Property {
        name: "C from AddWithCarry(NOT(Rn), 0, 1)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_C,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(!pre.reg.r[ops[1] as usize], 0, true).1
            },
        },
    },
    Property {
        name: "V == signed_overflow(0 - Rn)",
        check: PropertyCheck::FlagEq {
            flag: FLAG_V,
            expected: |pre: &CpuState, ops: &[u64]| {
                add_with_carry_u32(!pre.reg.r[ops[1] as usize], 0, true).2
            },
        },
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const RSBS: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSBS (Thumb-16, NEG)",
    encoding: Encoding {
        base: 0x0000_4240,
        width: 2,
        operand_fields: RSBS_OPERAND_FIELDS,
    },
    operands: RSBS_OPERANDS,
    setup: setup_rsbs,
    execute: execute_thumb16,
    properties: RSBS_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 77 — Compare and Branch on Zero (CBZ / CBNZ)
// ---------------------------------------------------------------------------
//
// M3+/M33 only — not part of ARMv6-M (Cortex-M0+/RP2040).
//
// Encoding: `1011 op0 i 1 imm5[4:0] Rn[2:0]`
// | Mnemonic | Base   | op (bit 11) | i (bit 9) | imm5 (bits 7:3)        |
// |----------|--------|-------------|-----------|------------------------|
// | CBZ      | 0xB100 | 0           | 1 bit     | 5 bits                 |
// | CBNZ     | 0xB900 | 1           | 1 bit     | 5 bits                 |
//
// Operation:
//   target = architectural_pc + ZeroExtend(i:imm5:0, 7)
//          = (PC + 4) + (imm6 * 2)
//   PC = if (op == 0 && Rn == 0) || (op == 1 && Rn != 0) { target }
//        else                                            { PC + 2 }
//
// CBZ/CBNZ are forward-only branches. They never modify any flag.
// Operand layout: `[Rn (encoded), imm6 (encoded), init_Rn (env, u32)]`.

const CBZ_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "imm6",
        bits: &[
            BitRange { lsb: 9, width: 1 }, // i bit (high bit of imm6)
            BitRange { lsb: 3, width: 5 }, // imm5 (low 5 bits of imm6)
        ],
    },
];

const CBZ_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm6",
        kind: OperandKind::Immediate { min: 0, max: 0x3F },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_cbz_cbnz(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[2] as u32;
}

fn cbz_target(pre: &CpuState, ops: &[u64]) -> u32 {
    let imm6 = ops[1] as u32;
    let offset = imm6 << 1;
    pre.reg.pc.wrapping_add(4).wrapping_add(offset)
}

fn prop_cbz_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let taken = pre.reg.r[rn] == 0;
    let expected = if taken {
        cbz_target(pre, ops)
    } else {
        pre.reg.pc.wrapping_add(2)
    };
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CBZ PC mismatch (taken iff Rn == 0)"))
    }
}

fn prop_cbnz_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let taken = pre.reg.r[rn] != 0;
    let expected = if taken {
        cbz_target(pre, ops)
    } else {
        pre.reg.pc.wrapping_add(2)
    };
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CBNZ PC mismatch (taken iff Rn != 0)"))
    }
}

const CBZ_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC matches taken/not-taken target (Rn == 0)",
        check: PropertyCheck::Custom(prop_cbz_pc),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_branch_sp_both_banks_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
];

const CBNZ_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC matches taken/not-taken target (Rn != 0)",
        check: PropertyCheck::Custom(prop_cbnz_pc),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_branch_sp_both_banks_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
];

pub const CBZ: InstructionSpec<CpuState> = InstructionSpec {
    name: "CBZ (Thumb-16, M33+)",
    encoding: Encoding {
        base: 0x0000_B100,
        width: 2,
        operand_fields: CBZ_FIELDS,
    },
    operands: CBZ_OPERANDS,
    setup: setup_cbz_cbnz,
    execute: execute_thumb16,
    properties: CBZ_PROPERTIES,
};

pub const CBNZ: InstructionSpec<CpuState> = InstructionSpec {
    name: "CBNZ (Thumb-16, M33+)",
    encoding: Encoding {
        base: 0x0000_B900,
        width: 2,
        operand_fields: CBZ_FIELDS,
    },
    operands: CBZ_OPERANDS,
    setup: setup_cbz_cbnz,
    execute: execute_thumb16,
    properties: CBNZ_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 79 — ADDW / SUBW Rd, Rn, #imm12 (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// M3+/M33-specific Thumb-32 plain-binary-immediate add/sub. No flags.
//
// Encoding (T4 in ARMv8-M ARM):
//   hw1 = `1111 0i10 0op5 0 Rn`   (op5 = 00000 ADDW, 01010 SUBW)
//   hw2 = `0 imm3 Rd imm8`
//   imm12 = i : imm3 : imm8
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]      (4 bits)
//   - i at bit 10      (high bit of imm12)
//   - imm8 at [23:16]  (low 8 bits of imm12)
//   - Rd at [27:24]    (4 bits)
//   - imm3 at [30:28]  (middle 3 bits of imm12)
//
// Bases (u32):
//   ADDW: 0x0000_F200
//   SUBW: 0x0000_F2A0
//
// Operation:
//   ADDW: Rd = Rn + ZeroExtend(imm12, 32)
//   SUBW: Rd = Rn - ZeroExtend(imm12, 32)
// No flag updates; PC += 4. Rn = 15 forms ADR T3/T4 (executor uses
// literal_base_pc()) but we restrict the operand domain to r0..=r12 to
// keep PC/SP/LR semantics out of scope.

const ADDW_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        // MSB-first across the runner's split-field assembler:
        //   imm12[11]    → bit 10
        //   imm12[10:8]  → bits [30:28]
        //   imm12[7:0]   → bits [23:16]
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const ADDW_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0xFFF },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_addw_subw(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
}

fn prop_addw_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.read_reg(rn).wrapping_add(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADDW Rd != Rn + imm12"))
    }
}

fn prop_subw_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.read_reg(rn).wrapping_sub(imm12);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBW Rd != Rn - imm12"))
    }
}

fn prop_addw_subw_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new("ADDW/SUBW must not modify Rn (Rd != Rn)"))
    }
}

const ADDW_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + imm12",
        check: PropertyCheck::Custom(prop_addw_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_addw_subw_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUBW_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - imm12",
        check: PropertyCheck::Custom(prop_subw_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_addw_subw_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADDW: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDW Rd, Rn, #imm12 (Thumb-32, T4)",
    encoding: Encoding {
        base: 0x0000_F200,
        width: 4,
        operand_fields: ADDW_FIELDS,
    },
    operands: ADDW_OPERANDS,
    setup: setup_addw_subw,
    execute: execute_thumb16,
    properties: ADDW_PROPERTIES,
};

pub const SUBW: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBW Rd, Rn, #imm12 (Thumb-32, T4)",
    encoding: Encoding {
        base: 0x0000_F2A0,
        width: 4,
        operand_fields: ADDW_FIELDS,
    },
    operands: ADDW_OPERANDS,
    setup: setup_addw_subw,
    execute: execute_thumb16,
    properties: SUBW_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 80 — MOVW / MOVT Rd, #imm16 (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// M3+/M33-specific Thumb-32 16-bit immediate moves.
//
// Encoding (T3):
//   hw1 = `1111 0i10 0op5 imm4`  (op5 = 00100 MOVW, 01100 MOVT)
//   hw2 = `0 imm3 Rd imm8`
//   imm16 = imm4 : i : imm3 : imm8
//
// Note: in MOVW/MOVT the hw1 [3:0] field which decodes as "Rn" for
// ADDW/SUBW is repurposed as imm4 (the high 4 bits of imm16).
//
// In u32 (hw2 << 16) | hw1, imm16 is split:
//   - imm16[15:12] (= imm4) at u32 [3:0]
//   - imm16[11]    (= i)    at u32 bit 10
//   - imm16[10:8]  (= imm3) at u32 [30:28]
//   - imm16[7:0]   (= imm8) at u32 [23:16]
//   - Rd                    at u32 [27:24]
//
// Bases (u32):
//   MOVW: 0x0000_F240  (hw1 = 0xF240, op5 bit 6 set)
//   MOVT: 0x0000_F2C0  (hw1 = 0xF2C0, op5 bits 7+6 set)
//
// Operations:
//   MOVW: Rd = ZeroExtend(imm16, 32)
//   MOVT: Rd[31:16] = imm16; Rd[15:0] preserved
// No flag updates; PC += 4. The init_Rd env operand seeds Rd before
// execute so MOVT's "preserve low halfword" property has a non-trivial
// pre-state to compare against.

const MOVW_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "imm16",
        // MSB-first split: imm4 (high 4 bits) → low 4 bits of u32,
        // i (bit 11) → u32 bit 10, imm3 → [30:28], imm8 → [23:16].
        bits: &[
            BitRange { lsb: 0, width: 4 },
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const MOVW_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm16",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_movw_movt(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rd = ops[0] as u8;
    state.reg.write_reg(rd, ops[2] as u32);
}

fn prop_movw_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let imm16 = ops[1] as u32;
    if post.reg.read_reg(rd) == imm16 {
        Ok(())
    } else {
        Err(PropFailure::new("MOVW Rd != ZeroExtend(imm16)"))
    }
}

fn prop_movt_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    // MOVT reads Rd's PRE-value: the low halfword is preserved, so the
    // expected value is built from pre.Rd.
    let rd = ops[0] as u8;
    let imm16 = ops[1] as u32;
    let expected = (pre.reg.read_reg(rd) & 0x0000_FFFF) | (imm16 << 16);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MOVT Rd != (pre.Rd & 0xFFFF) | (imm16 << 16)",
        ))
    }
}

const MOVW_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == ZeroExtend(imm16)",
        check: PropertyCheck::Custom(prop_movw_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const MOVT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd[31:16] == imm16, Rd[15:0] preserved",
        check: PropertyCheck::Custom(prop_movt_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MOVW: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOVW Rd, #imm16 (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F240,
        width: 4,
        operand_fields: MOVW_FIELDS,
    },
    operands: MOVW_OPERANDS,
    setup: setup_movw_movt,
    execute: execute_thumb16,
    properties: MOVW_PROPERTIES,
};

pub const MOVT: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOVT Rd, #imm16 (Thumb-32, T1)",
    encoding: Encoding {
        base: 0x0000_F2C0,
        width: 4,
        operand_fields: MOVW_FIELDS,
    },
    operands: MOVW_OPERANDS,
    setup: setup_movw_movt,
    execute: execute_thumb16,
    properties: MOVT_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 81 — SDIV / UDIV Rd, Rn, Rm (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// M33-specific Thumb-32 integer divide. No flags.
//
// Encoding:
//   hw1 = 1111 1011 10x1 Rn   (x bit 5: 0 = SDIV, 1 = UDIV)
//   hw2 = 1111 Rd 1111 Rm
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]
//   - Rm at [19:16]   (hw2 [3:0])
//   - Rd at [27:24]   (hw2 [11:8])
//
// Bases:
//   SDIV: 0xF0F0_FB90
//   UDIV: 0xF0F0_FBB0
//
// Operation (per ARMv8-M ARM):
//   SDIV: Rd = Rn / Rm (signed truncation toward zero); Rm == 0 → 0;
//         INT_MIN / -1 → INT_MIN (wrapping).
//   UDIV: Rd = Rn / Rm (unsigned); Rm == 0 → 0.
// CCR.DIV_0_TRP UsageFault is not modeled here.
// PC += 4. No flag updates.

const SDIV_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

/// ARM T32 general-register domain: {R0..R12, LR}. SP (UNPREDICTABLE for
/// SDIV/UDIV-style data ops) and PC (above max) excluded; LR is
/// architecturally valid and included so the runner exercises it.
const T32_REG_NO_SP: OperandKind = OperandKind::RegisterExcluding {
    max: 14,
    excluded_mask: 1 << 13,
};

const SDIV_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_sdiv_udiv(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // Seed Rn first, Rm last so under Rn==Rm aliasing the value is well-defined.
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_sdiv_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let n = pre.reg.read_reg(rn) as i32;
    let m = pre.reg.read_reg(rm) as i32;
    let expected = if m == 0 { 0 } else { n.wrapping_div(m) } as u32;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SDIV Rd != Rn / Rm (signed; 0 on div-by-zero, wrap on INT_MIN/-1)",
        ))
    }
}

fn prop_udiv_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let n = pre.reg.read_reg(rn);
    let m = pre.reg.read_reg(rm);
    let expected = if m == 0 { 0 } else { n / m };
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "UDIV Rd != Rn / Rm (unsigned; 0 on div-by-zero)",
        ))
    }
}

fn prop_div_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new("SDIV/UDIV must not modify Rn (Rd != Rn)"))
    }
}

fn prop_div_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("SDIV/UDIV must not modify Rm (Rd != Rm)"))
    }
}

const SDIV_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == sdiv(Rn, Rm)",
        check: PropertyCheck::Custom(prop_sdiv_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_div_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_div_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const UDIV_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == udiv(Rn, Rm)",
        check: PropertyCheck::Custom(prop_udiv_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_div_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_div_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const SDIV: InstructionSpec<CpuState> = InstructionSpec {
    name: "SDIV Rd, Rn, Rm (Thumb-32)",
    encoding: Encoding {
        base: 0xF0F0_FB90,
        width: 4,
        operand_fields: SDIV_FIELDS,
    },
    operands: SDIV_OPERANDS,
    setup: setup_sdiv_udiv,
    execute: execute_thumb16,
    properties: SDIV_PROPERTIES,
};

pub const UDIV: InstructionSpec<CpuState> = InstructionSpec {
    name: "UDIV Rd, Rn, Rm (Thumb-32)",
    encoding: Encoding {
        base: 0xF0F0_FBB0,
        width: 4,
        operand_fields: SDIV_FIELDS,
    },
    operands: SDIV_OPERANDS,
    setup: setup_sdiv_udiv,
    execute: execute_thumb16,
    properties: UDIV_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 82 — UBFX / SBFX (Thumb-32 bit field extract, M33-only)
// ---------------------------------------------------------------------------
//
// M33-specific Thumb-32 bit-field extract.
//
// Encoding:
//   hw1 = 1111 0011 op5 0 Rn   (op5 = 10100 SBFX, 11100 UBFX)
//   hw2 = 0 imm3 Rd imm2 0 widthm1
//   lsb = imm3 : imm2  (5 bits)
//   width = widthm1 + 1 (1..=32)
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]            (4 bits)
//   - imm2 at [23:22]        (low 2 bits of lsb)
//   - widthm1 at [20:16]     (5 bits)
//   - Rd at [27:24]          (4 bits)
//   - imm3 at [30:28]        (high 3 bits of lsb)
//
// Bases (op5 dispatch + bit 9 always 1):
//   SBFX: 0xF340 (bit 8 + bit 6 → 0x140)
//   UBFX: 0xF3C0 (bit 8 + 7 + 6 → 0x1C0)
//   ⇒ u32 base SBFX = 0x0000_F340, UBFX = 0x0000_F3C0
//
// Operand domain: lsb is 0..=15 and widthm1 is 0..=15 to guarantee
// `lsb + width <= 31` (ARM ARM constraint; outside this UBFX/SBFX is
// UNPREDICTABLE). Width range becomes 1..=16 — covers sub-byte and
// halfword extracts; full 32-bit/word extracts are not exercised.
//
// Operations:
//   UBFX: Rd = (Rn >> lsb) & ((1 << width) - 1)
//   SBFX: same value, then sign-extend from bit (width - 1)
// No flags. PC += 4.

const UBFX_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "lsb",
        // MSB-first: high 3 bits (imm3) at [30:28], low 2 bits (imm2) at [23:22].
        bits: &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ],
    },
    OperandField {
        name: "widthm1",
        bits: &[BitRange { lsb: 16, width: 5 }],
    },
];

const UBFX_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "lsb",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
    OperandDef {
        name: "widthm1",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_ubfx_sbfx(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    state.reg.write_reg(rn, ops[4] as u32);
}

#[inline]
fn bf_mask(width: u32) -> u32 {
    if width == 0 {
        0
    } else if width == 32 {
        u32::MAX
    } else {
        (1u32 << width) - 1
    }
}

fn prop_ubfx_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let lsb = ops[2] as u32;
    let width = (ops[3] as u32) + 1;
    let value = pre.reg.read_reg(rn);
    let expected = (value >> lsb) & bf_mask(width);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "UBFX Rd != (Rn >> lsb) & ((1 << width) - 1)",
        ))
    }
}

fn prop_sbfx_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let lsb = ops[2] as u32;
    let width = (ops[3] as u32) + 1;
    let value = pre.reg.read_reg(rn);
    let extracted = (value >> lsb) & bf_mask(width);
    let sign_bit = 1u32 << (width - 1);
    let expected = if extracted & sign_bit != 0 {
        extracted | !bf_mask(width)
    } else {
        extracted
    };
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBFX Rd != sign_extend((Rn >> lsb) & mask, width)",
        ))
    }
}

fn prop_bfx_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new("UBFX/SBFX must not modify Rn (Rd != Rn)"))
    }
}

const UBFX_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == (Rn >> lsb) & ((1 << width) - 1)",
        check: PropertyCheck::Custom(prop_ubfx_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_bfx_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SBFX_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == sign_extend((Rn >> lsb) & mask, width)",
        check: PropertyCheck::Custom(prop_sbfx_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_bfx_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const UBFX: InstructionSpec<CpuState> = InstructionSpec {
    name: "UBFX Rd, Rn, #lsb, #width (Thumb-32)",
    encoding: Encoding {
        base: 0x0000_F3C0,
        width: 4,
        operand_fields: UBFX_FIELDS,
    },
    operands: UBFX_OPERANDS,
    setup: setup_ubfx_sbfx,
    execute: execute_thumb16,
    properties: UBFX_PROPERTIES,
};

pub const SBFX: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBFX Rd, Rn, #lsb, #width (Thumb-32)",
    encoding: Encoding {
        base: 0x0000_F340,
        width: 4,
        operand_fields: UBFX_FIELDS,
    },
    operands: UBFX_OPERANDS,
    setup: setup_ubfx_sbfx,
    execute: execute_thumb16,
    properties: SBFX_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 83 — BFI / BFC (Thumb-32 bit-field insert/clear, M33-only)
// ---------------------------------------------------------------------------
//
// M33-specific Thumb-32 bit-field insert/clear.
//
// Encoding:
//   hw1 = 1111 0011 0110 Rn   (op5 = 10110, Rn = 15 → BFC; Rn ≠ 15 → BFI)
//   hw2 = 0 imm3 Rd imm2 0 msb
//   lsb = imm3 : imm2  (5 bits)
//   width = msb - lsb + 1
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]            (BFC: fixed 15; BFI: r0..=r12)
//   - Rd at [27:24]
//   - imm3 at [30:28]        (high 3 bits of lsb)
//   - imm2 at [23:22]        (low 2 bits of lsb)
//   - msb at [20:16]
//
// Bases (op5 = 10110 → bits 8 + 6 + 5 set, plus bit 9 always 1):
//   BFI: 0x0000_F360
//   BFC: 0x0000_F36F  (Rn = 15 baked in)
//
// Operand domain (msb >= lsb required by ARM ARM):
//   lsb in 0..=15, msb in 16..=31  ⇒  width in 2..=32, lsb+width <= 32.
//
// Operations:
//   BFI: Rd[lsb..lsb+width] := Rn[0..width]; other Rd bits preserved.
//   BFC: Rd[lsb..lsb+width] := 0; other Rd bits preserved.
// PC += 4. No flag updates.

#[inline]
fn bf_mask_at(lsb: u32, width: u32) -> u32 {
    let low = if width == 32 {
        u32::MAX
    } else {
        (1u32 << width) - 1
    };
    low << lsb
}

// ===== BFI =====

const BFI_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "lsb",
        bits: &[
            BitRange { lsb: 28, width: 3 }, // imm3 (high 3 bits)
            BitRange { lsb: 22, width: 2 }, // imm2 (low 2 bits)
        ],
    },
    OperandField {
        name: "msb",
        bits: &[BitRange { lsb: 16, width: 5 }],
    },
];

const BFI_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "lsb",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
    OperandDef {
        name: "msb",
        kind: OperandKind::Immediate { min: 16, max: 31 },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_bfi(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    // Seed Rd FIRST, then Rn — under Rd == Rn aliasing the Rn write
    // wins and we get a single-source-of-truth value in the shared
    // register. The spec property reads pre Rn for the source, so
    // aliasing is handled uniformly.
    state.reg.write_reg(rd, ops[4] as u32);
    state.reg.write_reg(rn, ops[5] as u32);
}

fn prop_bfi_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let lsb = ops[2] as u32;
    let msb = ops[3] as u32;
    let width = msb - lsb + 1;
    // BFI reads BOTH Rn (insert source) and Rd's PRE-value (bits outside
    // [lsb..=msb] are preserved).
    let src = pre.reg.read_reg(rn);
    let dst = pre.reg.read_reg(rd);
    let mask = bf_mask_at(lsb, width);
    let bits = ((src & bf_mask_at(0, width)) << lsb) & mask;
    let expected = (dst & !mask) | bits;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BFI Rd[lsb..lsb+width] != Rn[0..width] (other bits preserved)",
        ))
    }
}

fn prop_bfi_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new("BFI must not modify Rn (Rd != Rn)"))
    }
}

const BFI_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd[lsb..lsb+width] == Rn[0..width], other bits preserved",
        check: PropertyCheck::Custom(prop_bfi_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_bfi_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const BFI: InstructionSpec<CpuState> = InstructionSpec {
    name: "BFI Rd, Rn, #lsb, #width (Thumb-32)",
    encoding: Encoding {
        base: 0x0000_F360,
        width: 4,
        operand_fields: BFI_FIELDS,
    },
    operands: BFI_OPERANDS,
    setup: setup_bfi,
    execute: execute_thumb16,
    properties: BFI_PROPERTIES,
};

// ===== BFC =====

const BFC_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "lsb",
        bits: &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ],
    },
    OperandField {
        name: "msb",
        bits: &[BitRange { lsb: 16, width: 5 }],
    },
];

const BFC_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "lsb",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
    OperandDef {
        name: "msb",
        kind: OperandKind::Immediate { min: 16, max: 31 },
    },
    OperandDef {
        name: "init_Rd",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_bfc(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rd = ops[0] as u8;
    state.reg.write_reg(rd, ops[3] as u32);
}

fn prop_bfc_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let lsb = ops[1] as u32;
    let msb = ops[2] as u32;
    let width = msb - lsb + 1;
    // BFC reads Rd's PRE-value: bits outside [lsb..=msb] are preserved.
    let dst = pre.reg.read_reg(rd);
    let mask = bf_mask_at(lsb, width);
    let expected = dst & !mask;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BFC Rd[lsb..lsb+width] != 0 (other bits preserved)",
        ))
    }
}

const BFC_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd[lsb..lsb+width] == 0, other bits preserved",
        check: PropertyCheck::Custom(prop_bfc_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const BFC: InstructionSpec<CpuState> = InstructionSpec {
    name: "BFC Rd, #lsb, #width (Thumb-32)",
    encoding: Encoding {
        base: 0x0000_F36F,
        width: 4,
        operand_fields: BFC_FIELDS,
    },
    operands: BFC_OPERANDS,
    setup: setup_bfc,
    execute: execute_thumb16,
    properties: BFC_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 84 — B.W label (Thumb-2, T4 unconditional, M33-only)
// ---------------------------------------------------------------------------
//
// 32-bit unconditional branch with the same 25-bit signed offset
// encoding as BL but without the LR write.
//
// Encoding (T4):
//   hw1 = 11110 S imm10
//   hw2 = 10 J1 1 J2 imm11    (bit 14 = 0 distinguishes from BL)
//   offset = sign_extend25(S:I1:I2:imm10:imm11:0)
//   I1 = !(J1 ^ S), I2 = !(J2 ^ S)
//
// In u32 form (hw2 << 16) | hw1, the encoded 24-bit raw operand
// `S:J1:J2:imm10:imm11` is spread across 5 discontiguous slices,
// identical to BL's layout (the executor's `bl_offset_from_encoded`
// formula is reused for the property's expected target).
//
// Base: u32 = 0x9000_F000 (BL is 0xD000_F000; differs only in
// hw2[14], the BL/B.W marker).
//
// Operation:
//   PC = (pre.PC + 4) + offset
//   LR unchanged (unlike BL)

fn setup_b_uncond_wide(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_b_uncond_wide_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let encoded = ops[0] as u32;
    let offset = bl_offset_from_encoded(encoded);
    let expected = pre.reg.pc.wrapping_add(4).wrapping_add(offset as u32);
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "B.W T4 PC target mismatch against BL reference formula",
        ))
    }
}

const B_UNCOND_WIDE_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC == pre.PC + 4 + sign_extend25(S:I1:I2:imm10:imm11:0)",
        check: PropertyCheck::Custom(prop_b_uncond_wide_pc),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
    },
    Property {
        name: "LR unchanged (B.W does not link)",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_branch_sp_both_banks_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
];

pub const B_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "B.W (Thumb-2, T4 unconditional)",
    encoding: Encoding {
        base: 0x9000_F000,
        width: 4,
        // Same MSB-first slice layout as BL: v[23] = S, v[22] = J1,
        // v[21] = J2, v[20:11] = imm10, v[10:0] = imm11.
        operand_fields: &[OperandField {
            name: "encoded_imm",
            bits: &[
                BitRange { lsb: 10, width: 1 },
                BitRange { lsb: 29, width: 1 },
                BitRange { lsb: 27, width: 1 },
                BitRange { lsb: 0, width: 10 },
                BitRange { lsb: 16, width: 11 },
            ],
        }],
    },
    operands: &[OperandDef {
        name: "encoded_imm",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFF_FFFF,
        },
    }],
    setup: setup_b_uncond_wide,
    execute: execute_thumb16,
    properties: B_UNCOND_WIDE_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 85 — B<cond>.W T3 (wide conditional branch, M33-only)
// ---------------------------------------------------------------------------
//
// Wider-range conditional branch than the 16-bit B<cond> T1 form:
// 21-bit signed offset (vs. T1's 9-bit) and 4-byte instruction width
// (so the not-taken fall-through advances PC by 4, not 2).
//
// Encoding (T3):
//   hw1 = 11110 S cond imm6      (cond at [9:6], imm6 at [5:0])
//   hw2 = 10 J1 0 J2 imm11        (bit 12 = 0 distinguishes from B.W T4)
//   offset = sign_extend((S<<20) | (J2<<19) | (J1<<18) | (imm6<<12)
//                        | (imm11<<1), 21)
//   cond ∈ 0..=13  (14, 15 reserved)
//
// In u32 (hw2 << 16) | hw1:
//   - imm6 at [5:0]      (6 bits)
//   - cond at [9:6]      (4 bits)
//   - S at bit 10
//   - imm11 at [26:16]   (11 bits)
//   - J2 at bit 27
//   - J1 at bit 29
//
// Base: u32 = 0x8000_F000 (hw1 = 0xF000, hw2 = 0x8000).
//
// Operation:
//   taken:     PC = (pre.PC + 4) + offset
//   not taken: PC = pre.PC + 4   (T3 is 4 bytes)

/// Reference: raw 20-bit `S:J2:J1:imm6:imm11` → signed branch offset
/// in bytes (mirrors the cpu::decode formula for T3 conditional).
const fn b_cond_w_offset_from_encoded(encoded: u32) -> i32 {
    let s = (encoded >> 19) & 1;
    let j2 = (encoded >> 18) & 1;
    let j1 = (encoded >> 17) & 1;
    let imm6 = (encoded >> 11) & 0x3F;
    let imm11 = encoded & 0x7FF;
    let imm = (s << 20) | (j2 << 19) | (j1 << 18) | (imm6 << 12) | (imm11 << 1);
    let shift = 32 - 21;
    ((imm << shift) as i32) >> shift
}

const B_COND_W_OP_COND: usize = 0;
const B_COND_W_OP_ENC: usize = 1;
const B_COND_W_OP_INIT_N: usize = 2;
const B_COND_W_OP_INIT_Z: usize = 3;
const B_COND_W_OP_INIT_C: usize = 4;
const B_COND_W_OP_INIT_V: usize = 5;

const B_COND_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "cond",
        bits: &[BitRange { lsb: 6, width: 4 }],
    },
    OperandField {
        name: "encoded_imm",
        // MSB-first across 5 slices of the u32 instruction word:
        //   v[19] = S      → u32 bit 10
        //   v[18] = J2     → u32 bit 27
        //   v[17] = J1     → u32 bit 29
        //   v[16:11] = imm6 → u32 [5:0]
        //   v[10:0]  = imm11 → u32 [26:16]
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 27, width: 1 },
            BitRange { lsb: 29, width: 1 },
            BitRange { lsb: 0, width: 6 },
            BitRange { lsb: 16, width: 11 },
        ],
    },
];

const B_COND_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "cond",
        kind: OperandKind::Immediate { min: 0, max: 13 },
    },
    OperandDef {
        name: "encoded_imm",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xF_FFFF, // 20 bits
        },
    },
    OperandDef {
        name: "init_N",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_Z",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_V",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_b_cond_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.apsr.n = ops[B_COND_W_OP_INIT_N] != 0;
    state.reg.apsr.z = ops[B_COND_W_OP_INIT_Z] != 0;
    state.reg.apsr.c = ops[B_COND_W_OP_INIT_C] != 0;
    state.reg.apsr.v = ops[B_COND_W_OP_INIT_V] != 0;
}

fn prop_b_cond_w_pc(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let cond = ops[B_COND_W_OP_COND] as u8;
    let encoded = ops[B_COND_W_OP_ENC] as u32;
    let taken = eval_cond_b(cond, &pre.reg.apsr);
    let expected = if taken {
        let offset = b_cond_w_offset_from_encoded(encoded);
        pre.reg.pc.wrapping_add(4).wrapping_add(offset as u32)
    } else {
        pre.reg.pc.wrapping_add(4)
    };
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "B<cond>.W PC mismatch (taken/not-taken target; not-taken += 4)",
        ))
    }
}

const B_COND_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PC matches taken/not-taken target (4-byte fallthrough)",
        check: PropertyCheck::Custom(prop_b_cond_w_pc),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_branch_all_gpr_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_branch_sp_both_banks_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
];

pub const B_COND_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "B<cond>.W (Thumb-2, T3)",
    encoding: Encoding {
        base: 0x8000_F000,
        width: 4,
        operand_fields: B_COND_W_FIELDS,
    },
    operands: B_COND_W_OPERANDS,
    setup: setup_b_cond_w,
    execute: execute_thumb16,
    properties: B_COND_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 86 — PLD (immediate, T3) — Preload hint (M33-only)
// ---------------------------------------------------------------------------
//
// PLD/PLI are M33 cache-preload hint instructions. The emulator treats
// every preload variant as a no-op architecturally (no flag, register,
// or memory side effects beyond PC advance). This spec covers the PLD
// immediate T3 form; the same DecodedInsn::PreloadHint also matches PLI
// and the literal/register forms — those would need separate specs to
// exercise their encodings, but a single representative is enough to
// pin the "hints don't disturb state" invariant.
//
// Encoding (T3):
//   hw1 = 1111 1000 1001 Rn          (S=0, U=1, size=00, L=1)
//   hw2 = 1111 imm12                  (Rt = 15 baked in, encoding the hint)
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]      (4 bits)
//   - imm12 at [27:16] (12 bits)
//
// Base: 0xF000_F890 (hw1 = 0xF890, hw2 = 0xF000).
//
// Operand: Rn restricted to r0..=r12 to avoid Rn=15 (which would
// re-encode as the PC-relative PLD literal form, not Rn-relative).

const PLD_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const PLD_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0xFFF },
    },
];

fn setup_pld(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_pld_no_state_change(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.r != post.reg.r {
        return Err(PropFailure::new("PLD must not modify any GPR"));
    }
    if pre.reg.sp_main != post.reg.sp_main || pre.reg.sp_process != post.reg.sp_process {
        return Err(PropFailure::new("PLD must not modify SP (either bank)"));
    }
    if pre.reg.lr != post.reg.lr {
        return Err(PropFailure::new("PLD must not modify LR"));
    }
    Ok(())
}

const PLD_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs/SP/LR unchanged (PLD is a hint)",
        check: PropertyCheck::Custom(prop_pld_no_state_change),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const PLD_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "PLD [Rn, #imm12] (Thumb-2, T3)",
    encoding: Encoding {
        base: 0xF000_F890,
        width: 4,
        operand_fields: PLD_FIELDS,
    },
    operands: PLD_OPERANDS,
    setup: setup_pld,
    execute: execute_thumb16,
    properties: PLD_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 87 — MRS Rd, PRIMASK (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// M33-specific Thumb-32 read of a special register. The full MRS
// encoding selects the special register via the 8-bit `sysm` field,
// but each sysm value has different read semantics (APSR/EPSR/xPSR
// reconstruct from internal flag/IT state, MSP/PSP route via the SP
// banks, etc.). This spec focuses on `sysm = 16` (PRIMASK), the
// simplest non-trivial case: the read returns `state.primask as u32`
// (0 or 1).
//
// Encoding:
//   hw1 = 1111 0011 1110 1111  = 0xF3EF
//   hw2 = 1000 Rd sysm          (Rd at [11:8], sysm at [7:0])
//
// With sysm = 16 baked into the base, only Rd remains variable:
//   Base u32 = 0x8010_F3EF
//   Rd at u32 [27:24]
//
// Operation:
//   Rd = u32::from(state.primask)  (0 or 1)
// PRIMASK and other state unchanged. PC += 4. No flag updates.

const MRS_PRIMASK_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_PRIMASK_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_primask",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_mrs_primask(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.primask = ops[1] != 0;
}

fn prop_mrs_primask_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let expected = u32::from(pre.reg.primask);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MRS Rd != u32::from(pre.PRIMASK)"))
    }
}

fn prop_mrs_primask_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.primask == post.reg.primask {
        Ok(())
    } else {
        Err(PropFailure::new("MRS must not modify PRIMASK"))
    }
}

const MRS_PRIMASK_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.PRIMASK (0 or 1)",
        check: PropertyCheck::Custom(prop_mrs_primask_result),
    },
    Property {
        name: "PRIMASK unchanged",
        check: PropertyCheck::Custom(prop_mrs_primask_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MRS_PRIMASK: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, PRIMASK (Thumb-32)",
    encoding: Encoding {
        base: 0x8010_F3EF,
        width: 4,
        operand_fields: MRS_PRIMASK_FIELDS,
    },
    operands: MRS_PRIMASK_OPERANDS,
    setup: setup_mrs_primask,
    execute: execute_thumb16,
    properties: MRS_PRIMASK_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 88 — MSR PRIMASK, Rn (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Companion to MRS PRIMASK (Step 87): writes the low bit of Rn into
// state.primask. Other Rn bits are ignored per ARMv8-M ARM (PRIMASK is
// 1 bit wide).
//
// Encoding:
//   hw1 = 1111 0011 1000 Rn     = 0xF380 + Rn
//   hw2 = 1000 1000 sysm        = 0x8800 + sysm
//
// With sysm = 16 (PRIMASK) baked into base:
//   Base u32 = 0x8810_F380
//   Rn at u32 [3:0]
//
// Operation:
//   state.primask = (Rn & 1) != 0
// Rn unchanged. PC += 4. No flag updates.

const MSR_PRIMASK_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_PRIMASK_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_primask",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_msr_primask(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
    state.reg.primask = ops[2] != 0;
}

fn prop_msr_primask_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let expected = (pre.reg.r[rn] & 1) != 0;
    if post.reg.primask == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MSR PRIMASK != (pre.Rn & 1) != 0"))
    }
}

const MSR_PRIMASK_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PRIMASK == (pre.Rn & 1) != 0",
        check: PropertyCheck::Custom(prop_msr_primask_result),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MSR_PRIMASK: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR PRIMASK, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8810_F380,
        width: 4,
        operand_fields: MSR_PRIMASK_FIELDS,
    },
    operands: MSR_PRIMASK_OPERANDS,
    setup: setup_msr_primask,
    execute: execute_thumb16,
    properties: MSR_PRIMASK_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 89 — MRS / MSR CONTROL (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Read/write the CONTROL special register (sysm = 20). Bits:
//   0: nPRIV (privilege)
//   1: SPSEL (active stack pointer)
//   2: FPCA  (floating-point context active)
//   3: SFPA  (secure FP active)
//
// MRS CONTROL: Rd = state.control (low 8 bits, zero-extended).
// MSR CONTROL: in Thread mode (which init_rp2350_state sets),
// state.control = (Rn as u8) & 0x03 — only nPRIV and SPSEL are
// writable; bits 2..7 of state.control end up cleared. In Handler
// mode the SPSEL write would be ignored, but our runner always starts
// in Thread mode so we exercise the full 0x03 mask.
//
// Encoding:
//   MRS: hw1 = 0xF3EF (fixed), hw2 = 1000 Rd sysm
//   MSR: hw1 = 1111 0011 1000 Rn, hw2 = 1000 1000 sysm
// With sysm = 20:
//   MRS u32 base = 0x8014_F3EF, Rd at u32 [27:24]
//   MSR u32 base = 0x8814_F380, Rn at u32 [3:0]

// ===== MRS CONTROL =====

const MRS_CONTROL_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_CONTROL_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_control",
        kind: OperandKind::Immediate { min: 0, max: 0x0F },
    },
];

fn setup_mrs_control(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.control = ops[1] as u8;
}

fn prop_mrs_control_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let expected = pre.reg.control as u32;
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MRS Rd != pre.CONTROL (zero-extended u8)"))
    }
}

fn prop_mrs_control_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.control == post.reg.control {
        Ok(())
    } else {
        Err(PropFailure::new("MRS must not modify CONTROL"))
    }
}

const MRS_CONTROL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.CONTROL (zero-extended)",
        check: PropertyCheck::Custom(prop_mrs_control_result),
    },
    Property {
        name: "CONTROL unchanged",
        check: PropertyCheck::Custom(prop_mrs_control_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MRS_CONTROL: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, CONTROL (Thumb-32)",
    encoding: Encoding {
        base: 0x8014_F3EF,
        width: 4,
        operand_fields: MRS_CONTROL_FIELDS,
    },
    operands: MRS_CONTROL_OPERANDS,
    setup: setup_mrs_control,
    execute: execute_thumb16,
    properties: MRS_CONTROL_PROPERTIES,
};

// ===== MSR CONTROL =====

const MSR_CONTROL_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_CONTROL_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_control",
        kind: OperandKind::Immediate { min: 0, max: 0x0F },
    },
];

fn setup_msr_control(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
    state.reg.control = ops[2] as u8;
}

fn prop_msr_control_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    // Thread mode: post.CONTROL = pre.Rn[1:0] (bits 2..7 cleared).
    let expected = (pre.reg.r[rn] as u8) & 0x03;
    if post.reg.control == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MSR CONTROL != (pre.Rn as u8) & 0x03 (Thread mode)",
        ))
    }
}

const MSR_CONTROL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "CONTROL == (pre.Rn as u8) & 0x03 (Thread mode)",
        check: PropertyCheck::Custom(prop_msr_control_result),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MSR_CONTROL: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR CONTROL, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8814_F380,
        width: 4,
        operand_fields: MSR_CONTROL_FIELDS,
    },
    operands: MSR_CONTROL_OPERANDS,
    setup: setup_msr_control,
    execute: execute_thumb16,
    properties: MSR_CONTROL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 90 — MRS / MSR MSP (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Read/write the Main Stack Pointer (sysm = 8). MSP is the SP bank
// active in Handler mode and the default in Thread mode (when CONTROL
// bit 1 = 0).
//
// MRS MSP: Rd = state.sp_main (no alignment masking on read).
// MSR MSP: state.sp_main = pre.Rn & !0x3 (forces word alignment per
// ARMv8-M ARM C2.4.121). Other registers unaffected; sp_process is
// not touched.
//
// Encoding (sysm = 8):
//   MRS u32 base = 0x8008_F3EF, Rd at u32 [27:24]
//   MSR u32 base = 0x8808_F380, Rn at u32 [3:0]

// ===== MRS MSP =====

const MRS_MSP_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_MSP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_sp_main",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_mrs_msp(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.sp_main = ops[1] as u32;
}

fn prop_mrs_msp_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    if post.reg.r[rd] == pre.reg.sp_main {
        Ok(())
    } else {
        Err(PropFailure::new("MRS Rd != pre.sp_main"))
    }
}

fn prop_mrs_msp_sp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.sp_main == post.reg.sp_main && pre.reg.sp_process == post.reg.sp_process {
        Ok(())
    } else {
        Err(PropFailure::new("MRS must not modify either SP bank"))
    }
}

const MRS_MSP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.sp_main",
        check: PropertyCheck::Custom(prop_mrs_msp_result),
    },
    Property {
        name: "sp_main / sp_process unchanged",
        check: PropertyCheck::Custom(prop_mrs_msp_sp_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MRS_MSP: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, MSP (Thumb-32)",
    encoding: Encoding {
        base: 0x8008_F3EF,
        width: 4,
        operand_fields: MRS_MSP_FIELDS,
    },
    operands: MRS_MSP_OPERANDS,
    setup: setup_mrs_msp,
    execute: execute_thumb16,
    properties: MRS_MSP_PROPERTIES,
};

// ===== MSR MSP =====

const MSR_MSP_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_MSP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_msr_msp(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
}

fn prop_msr_msp_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let expected = pre.reg.r[rn] & !0x3;
    if post.reg.sp_main == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MSR sp_main != pre.Rn & !0x3"))
    }
}

fn prop_msr_msp_psp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.sp_process == post.reg.sp_process {
        Ok(())
    } else {
        Err(PropFailure::new("MSR MSP must not modify sp_process"))
    }
}

const MSR_MSP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "sp_main == pre.Rn & !0x3 (word-aligned)",
        check: PropertyCheck::Custom(prop_msr_msp_result),
    },
    Property {
        name: "sp_process unchanged",
        check: PropertyCheck::Custom(prop_msr_msp_psp_unchanged),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MSR_MSP: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR MSP, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8808_F380,
        width: 4,
        operand_fields: MSR_MSP_FIELDS,
    },
    operands: MSR_MSP_OPERANDS,
    setup: setup_msr_msp,
    execute: execute_thumb16,
    properties: MSR_MSP_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 91 — MRS / MSR PSP (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Read/write the Process Stack Pointer (sysm = 9). PSP is the SP bank
// active when CONTROL.SPSEL = 1 in Thread mode. The runner starts in
// Thread mode with SPSEL = 0 (MSP active) so PSP is the *inactive*
// bank during the MRS/MSR test — this is the symmetric companion to
// Step 90 (MSP).
//
// MRS PSP: Rd = state.sp_process.
// MSR PSP: state.sp_process = pre.Rn & !0x3 (word-aligned).
// sp_main is not touched.
//
// Encoding (sysm = 9):
//   MRS u32 base = 0x8009_F3EF, Rd at u32 [27:24]
//   MSR u32 base = 0x8809_F380, Rn at u32 [3:0]

// ===== MRS PSP =====

const MRS_PSP_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_PSP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_sp_process",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_mrs_psp(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.sp_process = ops[1] as u32;
}

fn prop_mrs_psp_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    if post.reg.r[rd] == pre.reg.sp_process {
        Ok(())
    } else {
        Err(PropFailure::new("MRS Rd != pre.sp_process"))
    }
}

fn prop_mrs_psp_sp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.sp_main == post.reg.sp_main && pre.reg.sp_process == post.reg.sp_process {
        Ok(())
    } else {
        Err(PropFailure::new("MRS must not modify either SP bank"))
    }
}

const MRS_PSP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.sp_process",
        check: PropertyCheck::Custom(prop_mrs_psp_result),
    },
    Property {
        name: "sp_main / sp_process unchanged",
        check: PropertyCheck::Custom(prop_mrs_psp_sp_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MRS_PSP: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, PSP (Thumb-32)",
    encoding: Encoding {
        base: 0x8009_F3EF,
        width: 4,
        operand_fields: MRS_PSP_FIELDS,
    },
    operands: MRS_PSP_OPERANDS,
    setup: setup_mrs_psp,
    execute: execute_thumb16,
    properties: MRS_PSP_PROPERTIES,
};

// ===== MSR PSP =====

const MSR_PSP_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_PSP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_msr_psp(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
}

fn prop_msr_psp_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let expected = pre.reg.r[rn] & !0x3;
    if post.reg.sp_process == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MSR sp_process != pre.Rn & !0x3"))
    }
}

fn prop_msr_psp_msp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.sp_main == post.reg.sp_main {
        Ok(())
    } else {
        Err(PropFailure::new("MSR PSP must not modify sp_main"))
    }
}

const MSR_PSP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "sp_process == pre.Rn & !0x3 (word-aligned)",
        check: PropertyCheck::Custom(prop_msr_psp_result),
    },
    Property {
        name: "sp_main unchanged",
        check: PropertyCheck::Custom(prop_msr_psp_msp_unchanged),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MSR_PSP: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR PSP, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8809_F380,
        width: 4,
        operand_fields: MSR_PSP_FIELDS,
    },
    operands: MSR_PSP_OPERANDS,
    setup: setup_msr_psp,
    execute: execute_thumb16,
    properties: MSR_PSP_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 92 — MRS / MSR APSR (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Read/write APSR (sysm = 0). Exercises the NZCV pack/unpack path
// through state.apsr <-> xPSR bits ([31:28] N/Z/C/V, plus Q at 27,
// GE at [19:16]).
//
// MRS APSR: Rd = state.apsr.to_xpsr_bits(). With Q/GE at default 0,
// the result is just (N<<31) | (Z<<30) | (C<<29) | (V<<28).
//
// MSR APSR: state.apsr = Apsr::from_xpsr_bits(pre.Rn) for sysm 0..=3
// (the executor merges APSR/IAPSR/EAPSR/xPSR write masks; sysm=0 is
// the simplest entry point). The property checks each flag bit of
// post.apsr against the corresponding bit of pre.Rn.
//
// Encoding (sysm = 0):
//   MRS u32 base = 0x8000_F3EF, Rd at u32 [27:24]
//   MSR u32 base = 0x8800_F380, Rn at u32 [3:0]

// ===== MRS APSR =====

const MRS_APSR_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_APSR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_N",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_Z",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_V",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_mrs_apsr(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.apsr.n = ops[1] != 0;
    state.reg.apsr.z = ops[2] != 0;
    state.reg.apsr.c = ops[3] != 0;
    state.reg.apsr.v = ops[4] != 0;
}

fn prop_mrs_apsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let mut expected: u32 = 0;
    if pre.reg.apsr.n {
        expected |= 1 << 31;
    }
    if pre.reg.apsr.z {
        expected |= 1 << 30;
    }
    if pre.reg.apsr.c {
        expected |= 1 << 29;
    }
    if pre.reg.apsr.v {
        expected |= 1 << 28;
    }
    if pre.reg.apsr.q {
        expected |= 1 << 27;
    }
    expected |= ((pre.reg.apsr.ge & 0xF) as u32) << 16;
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MRS APSR Rd != xpsr packing of pre.APSR"))
    }
}

const MRS_APSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == xpsr_bits(pre.APSR)",
        check: PropertyCheck::Custom(prop_mrs_apsr_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MRS_APSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, APSR (Thumb-32)",
    encoding: Encoding {
        base: 0x8000_F3EF,
        width: 4,
        operand_fields: MRS_APSR_FIELDS,
    },
    operands: MRS_APSR_OPERANDS,
    setup: setup_mrs_apsr,
    execute: execute_thumb16,
    properties: MRS_APSR_PROPERTIES,
};

// ===== MSR APSR =====

const MSR_APSR_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_APSR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_msr_apsr(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
}

fn prop_msr_apsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let v = pre.reg.r[rn];
    let exp_n = v & (1 << 31) != 0;
    let exp_z = v & (1 << 30) != 0;
    let exp_c = v & (1 << 29) != 0;
    let exp_v = v & (1 << 28) != 0;
    let exp_q = v & (1 << 27) != 0;
    let exp_ge = ((v >> 16) & 0xF) as u8;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != exp_c
        || post.reg.apsr.v != exp_v
        || post.reg.apsr.q != exp_q
        || post.reg.apsr.ge != exp_ge
    {
        return Err(PropFailure::new("MSR APSR != Apsr::from_xpsr_bits(pre.Rn)"));
    }
    Ok(())
}

const MSR_APSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "post.APSR == Apsr::from_xpsr_bits(pre.Rn)",
        check: PropertyCheck::Custom(prop_msr_apsr_result),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MSR_APSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR APSR, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8800_F380,
        width: 4,
        operand_fields: MSR_APSR_FIELDS,
    },
    operands: MSR_APSR_OPERANDS,
    setup: setup_msr_apsr,
    execute: execute_thumb16,
    properties: MSR_APSR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 93 — MOV.W Rd, Rm (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Wide register-form move. Special case of the Thumb-32 data-processing
// shifted-register family with op = MOV (op4 = 0010, Rn = 1111),
// shift type = LSL, and imm5 = 0 — i.e., no shift, no flag update.
// Other shift types (LSR/ASR/ROR) and S=1 forms are deferred.
//
// Encoding (T3, restricted to plain register move):
//   hw1 = 1110 1010 0100 1111  = 0xEA4F   (S=0, Rn=15)
//   hw2 = 0 000 Rd 00 00 Rm                (type=LSL, imm5=0)
//
// In u32 (hw2 << 16) | hw1:
//   - Rm at [19:16]  (4 bits)
//   - Rd at [27:24]  (4 bits)
//
// Base: u32 = 0x0000_EA4F.
//
// Operation:
//   Rd = Rm   (no shift, no flag updates)
// PC += 4. Rm is unchanged when not aliased with Rd.

const MOV_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const MOV_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_mov_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rm = ops[1] as u8;
    state.reg.write_reg(rm, ops[2] as u32);
}

fn prop_mov_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    if post.reg.read_reg(rd) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("MOV.W Rd != pre.Rm"))
    }
}

fn prop_mov_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("MOV.W must not modify Rm (Rd != Rm)"))
    }
}

const MOV_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rm",
        check: PropertyCheck::Custom(prop_mov_w_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_mov_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MOV_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOV.W Rd, Rm (Thumb-32, plain register move)",
    encoding: Encoding {
        base: 0x0000_EA4F,
        width: 4,
        operand_fields: MOV_W_FIELDS,
    },
    operands: MOV_W_OPERANDS,
    setup: setup_mov_w,
    execute: execute_thumb16,
    properties: MOV_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 94 — MVN.W Rd, Rm (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Wide register-form bitwise NOT — companion to Step 93's MOV.W.
// Special case of the Thumb-32 DataProcReg family with op4 = 0011
// (which dispatches as MVN when Rn = 15, otherwise ORN), Rn = 15,
// shift type = LSL, imm5 = 0, S = 0 (no flag update).
//
// Encoding (T2, plain register form):
//   hw1 = 1110 1010 0110 1111  = 0xEA6F   (S=0, Rn=15)
//   hw2 = 0 000 Rd 00 00 Rm                (type=LSL, imm5=0)
//
// In u32: Rm at [19:16], Rd at [27:24].
// Base: 0x0000_EA6F.
//
// Operation:
//   Rd = NOT(Rm)   (no flag updates)
// PC += 4.

const MVN_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const MVN_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_mvn_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rm = ops[1] as u8;
    state.reg.write_reg(rm, ops[2] as u32);
}

fn prop_mvn_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    if post.reg.read_reg(rd) == !pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("MVN.W Rd != !pre.Rm"))
    }
}

fn prop_mvn_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("MVN.W must not modify Rm (Rd != Rm)"))
    }
}

const MVN_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == !pre.Rm",
        check: PropertyCheck::Custom(prop_mvn_w_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_mvn_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MVN_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVN.W Rd, Rm (Thumb-32, plain register form)",
    encoding: Encoding {
        base: 0x0000_EA6F,
        width: 4,
        operand_fields: MVN_W_FIELDS,
    },
    operands: MVN_W_OPERANDS,
    setup: setup_mvn_w,
    execute: execute_thumb16,
    properties: MVN_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 95 — AND.W / ORR.W / EOR.W register form (Thumb-32)
// ---------------------------------------------------------------------------
//
// M33-specific Thumb-32 wide register-form bitwise logic. Members of
// the DataProcReg family: same encoding shape as MOV.W (Step 93) and
// MVN.W (Step 94) but with Rn != 15 (so op4 dispatches to AND/ORR/EOR
// instead of TST/MOV/MVN, and Rn is the LHS operand).
//
// Encoding (T2, plain register form, S=0, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 0 0 Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// op4 → mnemonic:
//   0000 → AND.W   (with Rn != 15)
//   0010 → ORR.W   (with Rn != 15)
//   0100 → EOR.W   (with Rn != 15 || S=0)
//
// Bases (u32):
//   AND.W: 0x0000_EA00
//   ORR.W: 0x0000_EA40
//   EOR.W: 0x0000_EA80
//
// Variables:
//   Rn at u32 [3:0]
//   Rm at u32 [19:16]
//   Rd at u32 [27:24]
//
// Operations (S=0 → no flag updates):
//   AND.W: Rd = Rn & Rm
//   ORR.W: Rd = Rn | Rm
//   EOR.W: Rd = Rn ^ Rm

const LOGIC_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const LOGIC_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_logic_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // Seed Rn first then Rm, so under Rn==Rm aliasing the register
    // ends up holding init_Rm — both sources read the same value.
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_and_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) & pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AND.W Rd != pre.Rn & pre.Rm"))
    }
}

fn prop_orr_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) | pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORR.W Rd != pre.Rn | pre.Rm"))
    }
}

fn prop_eor_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) ^ pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EOR.W Rd != pre.Rn ^ pre.Rm"))
    }
}

fn prop_logic_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new("logic.W must not modify Rn (Rd != Rn)"))
    }
}

fn prop_logic_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("logic.W must not modify Rm (Rd != Rm)"))
    }
}

const AND_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn & pre.Rm",
        check: PropertyCheck::Custom(prop_and_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_logic_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORR_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn | pre.Rm",
        check: PropertyCheck::Custom(prop_orr_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_logic_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EOR_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn ^ pre.Rm",
        check: PropertyCheck::Custom(prop_eor_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_logic_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const AND_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "AND.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EA00,
        width: 4,
        operand_fields: LOGIC_W_FIELDS,
    },
    operands: LOGIC_W_OPERANDS,
    setup: setup_logic_w,
    execute: execute_thumb16,
    properties: AND_W_PROPERTIES,
};

pub const ORR_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORR.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EA40,
        width: 4,
        operand_fields: LOGIC_W_FIELDS,
    },
    operands: LOGIC_W_OPERANDS,
    setup: setup_logic_w,
    execute: execute_thumb16,
    properties: ORR_W_PROPERTIES,
};

pub const EOR_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "EOR.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EA80,
        width: 4,
        operand_fields: LOGIC_W_FIELDS,
    },
    operands: LOGIC_W_OPERANDS,
    setup: setup_logic_w,
    execute: execute_thumb16,
    properties: EOR_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 96 — BIC.W / ORN.W register form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// M33-specific Thumb-32 wide register-form "AND-NOT" / "OR-NOT".
// Companion logical ops to AND.W / ORR.W / EOR.W (Step 95).
//
// Encoding (T2, plain register form, S=0, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 0 0 Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// op4 → mnemonic:
//   0001 → BIC.W   (always BIC; no special case)
//   0011 → ORN.W   (with Rn != 15; Rn=15 dispatches as MVN.W)
//
// Bases (u32):
//   BIC.W: 0x0000_EA20
//   ORN.W: 0x0000_EA60
//
// Operations (S=0 → no flag updates):
//   BIC.W: Rd = Rn & !Rm
//   ORN.W: Rd = Rn | !Rm

const BIC_ORN_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const BIC_ORN_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_bic_orn_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_bic_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) & !pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BIC.W Rd != pre.Rn & !pre.Rm"))
    }
}

fn prop_orn_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) | !pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORN.W Rd != pre.Rn | !pre.Rm"))
    }
}

fn prop_bic_orn_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BIC.W/ORN.W must not modify Rn (Rd != Rn)",
        ))
    }
}

fn prop_bic_orn_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BIC.W/ORN.W must not modify Rm (Rd != Rm)",
        ))
    }
}

const BIC_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn & !pre.Rm",
        check: PropertyCheck::Custom(prop_bic_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_bic_orn_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_bic_orn_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORN_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn | !pre.Rm",
        check: PropertyCheck::Custom(prop_orn_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_bic_orn_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_bic_orn_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const BIC_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "BIC.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EA20,
        width: 4,
        operand_fields: BIC_ORN_W_FIELDS,
    },
    operands: BIC_ORN_W_OPERANDS,
    setup: setup_bic_orn_w,
    execute: execute_thumb16,
    properties: BIC_W_PROPERTIES,
};

pub const ORN_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORN.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EA60,
        width: 4,
        operand_fields: BIC_ORN_W_FIELDS,
    },
    operands: BIC_ORN_W_OPERANDS,
    setup: setup_bic_orn_w,
    execute: execute_thumb16,
    properties: ORN_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 97 — ADD.W / SUB.W register form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// M33-specific Thumb-32 wide register-form arithmetic. Members of the
// DataProcReg family with Rn != 15 (so op4 dispatches to ADD/SUB
// instead of CMN/CMP variants). S = 0 throughout, so no flag updates;
// the flag-setting variants would be ADDS.W / SUBS.W.
//
// Encoding (T3, plain register form, S=0, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 0 0 Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// op4 → mnemonic:
//   1000 → ADD.W   (Rn != 15)
//   1101 → SUB.W   (Rn != 15)
//
// Bases (u32):
//   ADD.W: 0x0000_EB00
//   SUB.W: 0x0000_EBA0
//
// Variables: Rn at u32 [3:0], Rm at [19:16], Rd at [27:24].
//
// Operations (S=0, no flag updates):
//   ADD.W: Rd = Rn + Rm   (wrapping)
//   SUB.W: Rd = Rn - Rm   (wrapping)

const ARITH_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const ARITH_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_arith_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_add_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn).wrapping_add(pre.reg.read_reg(rm));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADD.W Rd != pre.Rn + pre.Rm (wrapping)"))
    }
}

fn prop_sub_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn).wrapping_sub(pre.reg.read_reg(rm));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUB.W Rd != pre.Rn - pre.Rm (wrapping)"))
    }
}

fn prop_arith_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADD.W/SUB.W must not modify Rn (Rd != Rn)",
        ))
    }
}

fn prop_arith_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADD.W/SUB.W must not modify Rm (Rd != Rm)",
        ))
    }
}

const ADD_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn + pre.Rm (wrapping)",
        check: PropertyCheck::Custom(prop_add_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_arith_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn - pre.Rm (wrapping)",
        check: PropertyCheck::Custom(prop_sub_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_arith_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADD_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EB00,
        width: 4,
        operand_fields: ARITH_W_FIELDS,
    },
    operands: ARITH_W_OPERANDS,
    setup: setup_arith_w,
    execute: execute_thumb16,
    properties: ADD_W_PROPERTIES,
};

pub const SUB_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EBA0,
        width: 4,
        operand_fields: ARITH_W_FIELDS,
    },
    operands: ARITH_W_OPERANDS,
    setup: setup_arith_w,
    execute: execute_thumb16,
    properties: SUB_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 98 — ADC.W / SBC.W register form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Carry-aware arithmetic. The result depends on pre.APSR.C, so the
// init_C env operand toggles the carry polarity.
//
// Encoding (T2, plain register form, S=0, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 0 0 Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// op4 → mnemonic:
//   1010 → ADC.W   (Rd = Rn + Rm + pre.C)
//   1011 → SBC.W   (Rd = Rn - Rm - !pre.C, via AddWithCarry(Rn, !Rm, pre.C))
//
// Bases (u32):
//   ADC.W: 0x0000_EB40
//   SBC.W: 0x0000_EB60
//
// S=0 → no flag updates (the result depends on pre.C but does not
// modify any flag).

const ADC_SBC_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const ADC_SBC_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_adc_sbc_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
    state.reg.apsr.c = ops[5] != 0;
}

fn prop_adc_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (expected, _, _) =
        add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W Rd != AddWithCarry(pre.Rn, pre.Rm, pre.C)",
        ))
    }
}

fn prop_sbc_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (expected, _, _) =
        add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBC.W Rd != AddWithCarry(pre.Rn, !pre.Rm, pre.C)",
        ))
    }
}

fn prop_adc_sbc_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W/SBC.W must not modify Rn (Rd != Rn)",
        ))
    }
}

fn prop_adc_sbc_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W/SBC.W must not modify Rm (Rd != Rm)",
        ))
    }
}

const ADC_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, Rm, pre.C)",
        check: PropertyCheck::Custom(prop_adc_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_adc_sbc_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SBC_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, !Rm, pre.C)",
        check: PropertyCheck::Custom(prop_sbc_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_adc_sbc_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADC_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADC.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EB40,
        width: 4,
        operand_fields: ADC_SBC_W_FIELDS,
    },
    operands: ADC_SBC_W_OPERANDS,
    setup: setup_adc_sbc_w,
    execute: execute_thumb16,
    properties: ADC_W_PROPERTIES,
};

pub const SBC_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBC.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EB60,
        width: 4,
        operand_fields: ADC_SBC_W_FIELDS,
    },
    operands: ADC_SBC_W_OPERANDS,
    setup: setup_adc_sbc_w,
    execute: execute_thumb16,
    properties: SBC_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 99 — RSB.W register form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Reverse subtract — companion to SUB.W. The Thumb-16 RSBS spec
// (Step 76) handled Rd = -Rn, which is RSB Rd, Rn, #0; this spec
// covers the wider Thumb-32 register form Rd = Rm - Rn.
//
// Encoding (T1, S=0, type=LSL imm5=0):
//   hw1 = 1110 1010 1110 0 0 Rn   = 0xEBC0 + Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// Base: u32 = 0x0000_EBC0.
//
// Operation (S=0, no flag updates):
//   Rd = AddWithCarry(!Rn, Rm, 1) = Rm - Rn (wrapping)

const RSB_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const RSB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_rsb_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_rsb_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rm).wrapping_sub(pre.reg.read_reg(rn));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("RSB.W Rd != pre.Rm - pre.Rn (wrapping)"))
    }
}

fn prop_rsb_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new("RSB.W must not modify Rn (Rd != Rn)"))
    }
}

fn prop_rsb_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("RSB.W must not modify Rm (Rd != Rm)"))
    }
}

const RSB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rm - pre.Rn (wrapping)",
        check: PropertyCheck::Custom(prop_rsb_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_rsb_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_rsb_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const RSB_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSB.W Rd, Rn, Rm (Thumb-32, plain register)",
    encoding: Encoding {
        base: 0x0000_EBC0,
        width: 4,
        operand_fields: RSB_W_FIELDS,
    },
    operands: RSB_W_OPERANDS,
    setup: setup_rsb_w,
    execute: execute_thumb16,
    properties: RSB_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 100 — LDR.W (immediate, T3) — Thumb-32 word load (M33-only)
// ---------------------------------------------------------------------------
//
// Wide-form LDR with positive 12-bit unsigned offset, no writeback.
//
// Encoding (T3):
//   hw1 = 1111 1000 1101 Rn    (S=0, U=1, size=10 word, L=1 load)
//   hw2 = Rt imm12              (Rt at [15:12], imm12 at [11:0])
//
// Effective address: Rn + imm12 (byte offset, no scaling).
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]      (4 bits)
//   - imm12 at [27:16] (12 bits, low 2 forced to 0 → word-aligned)
//   - Rt at [31:28]    (4 bits)
//
// Base: u32 = 0x0000_F8D0.
//
// The imm12 field carries the raw 12-bit byte offset — any alignment.
//
// Operation:
//   Rt = memory_word[Rn + imm12]
// Rn unchanged (no writeback). PC += 4. No flag updates.

const LDR_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDR_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const LDR_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldr_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let init_mem = ops[3] as u32;
    let rn_base = state.reg.pc.wrapping_add(LDR_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm12);
    // Write byte-by-byte so unaligned addresses (imm12 not ≡ 0 mod 4) work
    // with the aligned-only MockBus (the executor uses read32_any which
    // reassembles from byte reads).
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldr_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDR.W Rt != memory[Rn + imm12]"))
    }
}

fn prop_ldr_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W must not modify Rn (no writeback in T3)",
        ))
    }
}

const LDR_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Rn + imm12]",
        check: PropertyCheck::Custom(prop_ldr_w_result),
    },
    Property {
        name: "Rn unchanged (T3 no writeback, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldr_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDR_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F8D0,
        width: 4,
        operand_fields: LDR_W_FIELDS,
    },
    operands: LDR_W_OPERANDS,
    setup: setup_ldr_w,
    execute: execute_thumb16,
    properties: LDR_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 101 — STR.W T3 wide-form word store (M33-only)
// ---------------------------------------------------------------------------
//
// Companion to Step 100's LDR.W. Same encoding shape (positive 12-bit
// unsigned offset, no writeback) with L=0.
//
// Encoding (T3):
//   hw1 = 1111 1000 1100 Rn   (S=0, U=1, size=10 word, L=0)
//   hw2 = Rt imm12
//
// In u32: Rn at [3:0], imm12 at [27:16] (full 12-bit raw byte offset),
// Rt at [31:28].
//
// Base: 0x0000_F8C0.
//
// Operation:
//   memory_word[Rn + imm12] = Rt
// Rt and Rn unchanged. PC += 4. No flag updates.

const STR_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const STR_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STR_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_str_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    // Rt first, then Rn — under Rt == Rn aliasing the Rn write wins and
    // the shared register holds rn_base; the bus property reads
    // pre.r[rt] (post-setup snapshot) for the expected stored value,
    // so aliasing is handled uniformly.
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(STR_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
}

fn prop_str_w_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let rn_base = pre.reg.r[rn];
    let addr = rn_base.wrapping_add(imm12);
    let expected = pre.reg.r[rt];
    let actual = post_bus.peek_u32(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STR.W memory_word[Rn + imm12] != Rt"))
    }
}

const STR_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STR_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn + imm12] == Rt",
    check: prop_str_w_mem_written,
}];

pub const STR_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F8C0,
        width: 4,
        operand_fields: STR_W_FIELDS,
    },
    operands: STR_W_OPERANDS,
    setup: setup_str_w,
    execute: execute_thumb16,
    properties: STR_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 102 — LDRB.W / STRB.W T3 byte load/store (M33-only)
// ---------------------------------------------------------------------------
//
// Thumb-32 byte forms of the T3 load/store family. Same encoding
// shape as LDR.W / STR.W (Steps 100/101) but with size = 00.
//
// Encoding (T3):
//   hw1 = 1111 1000 0 U 00 L Rn
//   hw2 = Rt imm12
//
// With U=1, S=0:
//   LDRB.W (L=1): hw1 base = 0xF890, Rt != 15 (Rt=15 is the PLD hint)
//   STRB.W (L=0): hw1 base = 0xF880
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]
//   - imm12 at [27:16]   (full 12 bits, no alignment for byte access)
//   - Rt at [31:28]
//
// Operations:
//   LDRB.W: Rt = zero_extend(memory_byte[Rn + imm12])
//   STRB.W: memory_byte[Rn + imm12] = Rt & 0xFF
// PC += 4. No flag updates.

const LDRB_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const LDRB_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrb_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc.wrapping_add(LDRB_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm12);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrb_w: MockBus write8 must succeed");
}

fn prop_ldrb_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32; // zero-extended u8
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W Rt != zero_extend(memory_byte[Rn + imm12])",
        ))
    }
}

fn prop_ldrb_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W must not modify Rn (T3 no writeback, unless Rt == Rn)",
        ))
    }
}

const LDRB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_byte[Rn + imm12])",
        check: PropertyCheck::Custom(prop_ldrb_w_result),
    },
    Property {
        name: "Rn unchanged (T3 no writeback, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrb_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRB_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F890,
        width: 4,
        operand_fields: LDRB_W_FIELDS,
    },
    operands: LDRB_W_OPERANDS,
    setup: setup_ldrb_w,
    execute: execute_thumb16,
    properties: LDRB_W_PROPERTIES,
};

// ===== STRB.W T3 =====

const STRB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STRB_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_strb_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(STRB_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
}

fn prop_strb_w_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let rn_base = pre.reg.r[rn];
    let addr = rn_base.wrapping_add(imm12);
    let expected = (pre.reg.r[rt] & 0xFF) as u8;
    let actual = post_bus.peek_u8(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRB.W memory_byte[Rn + imm12] != Rt & 0xFF",
        ))
    }
}

const STRB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STRB_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn + imm12] == Rt & 0xFF",
    check: prop_strb_w_mem_written,
}];

pub const STRB_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F880,
        width: 4,
        operand_fields: LDRB_W_FIELDS,
    },
    operands: STRB_W_OPERANDS,
    setup: setup_strb_w,
    execute: execute_thumb16,
    properties: STRB_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 103 — LDRH.W / STRH.W T3 halfword load/store (M33-only)
// ---------------------------------------------------------------------------
//
// Thumb-32 halfword forms of the T3 load/store family. Same encoding
// shape as LDR.W / STR.W (Steps 100/101) and LDRB.W / STRB.W
// (Step 102) but with size = 01.
//
// Encoding (T3, S=0, U=1):
//   hw1 = 1111 1000 0 1 01 L Rn
//   LDRH.W (L=1): hw1 base = 0xF8B0
//   STRH.W (L=0): hw1 base = 0xF8A0
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]
//   - imm12 at [27:16]   (full 12-bit raw byte offset)
//   - Rt at [31:28]
//
// Operations:
//   LDRH.W: Rt = zero_extend(memory_half[Rn + imm12])
//   STRH.W: memory_half[Rn + imm12] = Rt & 0xFFFF
// PC += 4. No flag updates.

const LDRH_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRH_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate { min: 0, max: 65535 },
    },
];

const LDRH_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrh_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc.wrapping_add(LDRH_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm12);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_w: MockBus write8 must succeed");
    }
}

fn prop_ldrh_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32; // zero-extended u16
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W Rt != zero_extend(memory_half[Rn + imm12])",
        ))
    }
}

fn prop_ldrh_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W must not modify Rn (T3 no writeback, unless Rt == Rn)",
        ))
    }
}

const LDRH_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_half[Rn + imm12])",
        check: PropertyCheck::Custom(prop_ldrh_w_result),
    },
    Property {
        name: "Rn unchanged (T3 no writeback, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrh_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRH_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F8B0,
        width: 4,
        operand_fields: LDRH_W_FIELDS,
    },
    operands: LDRH_W_OPERANDS,
    setup: setup_ldrh_w,
    execute: execute_thumb16,
    properties: LDRH_W_PROPERTIES,
};

// ===== STRH.W T3 =====

const STRH_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STRH_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_strh_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(STRH_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
}

fn prop_strh_w_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let rn_base = pre.reg.r[rn];
    let addr = rn_base.wrapping_add(imm12);
    let expected = (pre.reg.r[rt] & 0xFFFF) as u16;
    let actual = post_bus.peek_u16(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH.W memory_half[Rn + imm12] != Rt & 0xFFFF",
        ))
    }
}

const STRH_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STRH_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_half[Rn + imm12] == Rt & 0xFFFF",
    check: prop_strh_w_mem_written,
}];

pub const STRH_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F8A0,
        width: 4,
        operand_fields: LDRH_W_FIELDS,
    },
    operands: STRH_W_OPERANDS,
    setup: setup_strh_w,
    execute: execute_thumb16,
    properties: STRH_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 104 — LDRSB.W / LDRSH.W T3 signed byte/half load (M33-only)
// ---------------------------------------------------------------------------
//
// Thumb-32 sign-extending load forms of the T3 family. Same encoding
// shape as LDR.W / LDRB.W / LDRH.W (Steps 100/102/103) but with S = 1
// (sign-extend on load). Rounds out the T3 load coverage: word, byte
// (zero-extend), halfword (zero-extend), byte (sign-extend), halfword
// (sign-extend).
//
// Encoding (T3):
//   hw1 = 1111 1001 size 1 Rn   (S=1, U=1, L=1)
//   hw2 = Rt imm12
//
// LDRSB.W (size=00): hw1 base = 0xF990   (Rt != 15; Rt=15 is the PLI hint)
// LDRSH.W (size=01): hw1 base = 0xF9B0
//
// Operations:
//   LDRSB.W: Rt = sign_extend(memory_byte[Rn + imm12])
//   LDRSH.W: Rt = sign_extend(memory_half[Rn + imm12])  (halfword-aligned)
// PC += 4. No flag updates.

// ===== LDRSB.W =====

const LDRSB_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRSB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const LDRS_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrsb_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc.wrapping_add(LDRS_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm12);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrsb_w: MockBus write8 must succeed");
}

fn prop_ldrsb_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u8 as i8 as i32 as u32; // sign-extend byte → u32
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W Rt != sign_extend(memory_byte[Rn + imm12])",
        ))
    }
}

fn prop_ldrs_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W/LDRSH.W must not modify Rn (T3 no writeback, unless Rt == Rn)",
        ))
    }
}

const LDRSB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_byte[Rn + imm12])",
        check: PropertyCheck::Custom(prop_ldrsb_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrs_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRSB_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F990,
        width: 4,
        operand_fields: LDRSB_W_FIELDS,
    },
    operands: LDRSB_W_OPERANDS,
    setup: setup_ldrsb_w,
    execute: execute_thumb16,
    properties: LDRSB_W_PROPERTIES,
};

// ===== LDRSH.W =====

const LDRSH_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRSH_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate { min: 0, max: 65535 },
    },
];

fn setup_ldrsh_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc.wrapping_add(LDRS_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm12);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_w: MockBus write8 must succeed");
    }
}

fn prop_ldrsh_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u16 as i16 as i32 as u32; // sign-extend halfword → u32
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH.W Rt != sign_extend(memory_half[Rn + imm12])",
        ))
    }
}

const LDRSH_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_half[Rn + imm12])",
        check: PropertyCheck::Custom(prop_ldrsh_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrs_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRSH_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [Rn, #imm12] (Thumb-32, T3)",
    encoding: Encoding {
        base: 0x0000_F9B0,
        width: 4,
        operand_fields: LDRSH_W_FIELDS,
    },
    operands: LDRSH_W_OPERANDS,
    setup: setup_ldrsh_w,
    execute: execute_thumb16,
    properties: LDRSH_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 105 — LDR.W (literal, T2) — Thumb-32 PC-relative load (M33)
// ---------------------------------------------------------------------------
//
// Thumb-32 wide-form PC-relative literal word load. Same group as the
// Step 100 LDR.W (T3 immediate) but with Rn = PC = 15 (encoded into the
// base) and the 12-bit offset interpreted as positive (U = 1) or
// negative (U = 0). This spec covers the U = 1 form.
//
// Encoding (T2, U=1):
//   hw1 = 1111 1000 1101 1111   = 0xF8DF
//   hw2 = Rt imm12
//
// Effective address: Align(PC, 4) + imm12 = literal_base_pc() + imm12.
// The imm12 field carries the raw 12-bit byte offset — any alignment.
//
// In u32 (hw2 << 16) | hw1:
//   - imm12 at [27:16] (full 12-bit raw byte offset)
//   - Rt at [31:28]
//
// Base: u32 = 0x0000_F8DF.
//
// Operation:
//   Rt = memory_word[literal_base_pc() + imm12]
// PC += 4. No flag updates. No register-bank changes (Rn = 15 is
// implicit PC, not r15).

const LDR_LITERAL_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDR_LITERAL_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_ldr_literal_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm12 = ops[1] as u32;
    let init_mem = ops[2] as u32;
    let base = state.reg.literal_base_pc();
    let addr = base.wrapping_add(imm12);
    // Write byte-by-byte so unaligned addresses (imm12 not ≡ 0 mod 4) work
    // with the aligned-only MockBus (the executor uses read32_any which
    // reassembles from byte reads).
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldr_literal_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_literal_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[2] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W literal Rt != memory_word[Align(PC,4) + imm12]",
        ))
    }
}

const LDR_LITERAL_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory_word[Align(PC, 4) + imm12]",
        check: PropertyCheck::Custom(prop_ldr_literal_w_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDR_LITERAL_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [PC, #imm12] (Thumb-32, T2 literal)",
    encoding: Encoding {
        base: 0x0000_F8DF,
        width: 4,
        operand_fields: LDR_LITERAL_W_FIELDS,
    },
    operands: LDR_LITERAL_W_OPERANDS,
    setup: setup_ldr_literal_w,
    execute: execute_thumb16,
    properties: LDR_LITERAL_W_PROPERTIES,
};

// ===========================================================================
// LDRB_LITERAL_W / LDRH_LITERAL_W / LDRSB_LITERAL_W / LDRSH_LITERAL_W
//
// Thumb-32 PC-relative literal loads for byte/halfword/signed-byte/signed-half.
// These are the Rn=15 cases of decode_load_store_single for ops Ldrb/Ldrh/
// Ldrsb/Ldrsh (U=1, positive offset only, mirroring LDR_LITERAL_W).
//
// hw1 layout (bits[15:9]=1111100, Rn=1111=PC):
//   LDRB  (S=0, U=1, size=00, L=1): hw1 = 0xF89F  base u32 = 0x0000_F89F
//   LDRH  (S=0, U=1, size=01, L=1): hw1 = 0xF8BF  base u32 = 0x0000_F8BF
//   LDRSB (S=1, U=1, size=00, L=1): hw1 = 0xF99F  base u32 = 0x0000_F99F
//   LDRSH (S=1, U=1, size=01, L=1): hw1 = 0xF9BF  base u32 = 0x0000_F9BF
//
// hw2 = Rt : imm12 (16 bits). Effective address: Align(PC,4) + imm12.
// For halfword loads imm12 must be even; the spec encodes imm12_half at
// u32[27:17] (11 bits, multiply by 2 in setup). Byte loads accept any imm12.
//
// Operations (U=1 — positive offset form):
//   LDRB:  Rt = zero_extend(memory_byte[literal_base_pc() + imm12])
//   LDRH:  Rt = zero_extend(memory_half[literal_base_pc() + imm12])
//   LDRSB: Rt = sign_extend(memory_byte[literal_base_pc() + imm12])
//   LDRSH: Rt = sign_extend(memory_half[literal_base_pc() + imm12])
// PC += 4. No flag updates. No register-bank changes (Rn=15 is implicit PC).
// ===========================================================================

// ---------------------------------------------------------------------------
// LDRB_LITERAL_W — zero-extend byte, PC-relative
// ---------------------------------------------------------------------------

const LDRB_LITERAL_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRB_LITERAL_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

fn setup_ldrb_literal_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm12 = ops[1] as u32;
    let init_mem = ops[2] as u8;
    let base = state.reg.literal_base_pc();
    let addr = base.wrapping_add(imm12);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrb_literal_w: MockBus write8 must succeed");
}

fn prop_ldrb_literal_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[2] as u32; // zero-extended u8
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W literal Rt != zero_extend(memory_byte[Align(PC,4) + imm12])",
        ))
    }
}

const LDRB_LITERAL_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_byte[Align(PC, 4) + imm12])",
        check: PropertyCheck::Custom(prop_ldrb_literal_w_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRB_LITERAL_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [PC, #imm12] (Thumb-32, T1 literal, zero-extend byte)",
    encoding: Encoding {
        base: 0x0000_F89F,
        width: 4,
        operand_fields: LDRB_LITERAL_W_FIELDS,
    },
    operands: LDRB_LITERAL_W_OPERANDS,
    setup: setup_ldrb_literal_w,
    execute: execute_thumb16,
    properties: LDRB_LITERAL_W_PROPERTIES,
};

// ---------------------------------------------------------------------------
// LDRH_LITERAL_W — zero-extend halfword, PC-relative
// ---------------------------------------------------------------------------
//
// imm12 must be halfword-aligned. Encode as imm12_half at u32[27:17] (11
// bits); setup multiplies by 2. This mirrors the pattern in LDRH_W.

const LDRH_LITERAL_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRH_LITERAL_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate { min: 0, max: 65535 },
    },
];

fn setup_ldrh_literal_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm12 = ops[1] as u32;
    let init_mem = ops[2] as u16;
    let base = state.reg.literal_base_pc();
    let addr = base.wrapping_add(imm12);
    // Byte-wise write: the address may be unaligned (full imm12 domain)
    // and MockBus write16 is aligned-only.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_literal_w: MockBus write8 must succeed");
    }
}

fn prop_ldrh_literal_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[2] as u32; // zero-extended u16
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W literal Rt != zero_extend(memory_half[Align(PC,4) + imm12])",
        ))
    }
}

const LDRH_LITERAL_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_half[Align(PC, 4) + imm12])",
        check: PropertyCheck::Custom(prop_ldrh_literal_w_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRH_LITERAL_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [PC, #imm12] (Thumb-32, T1 literal, zero-extend halfword)",
    encoding: Encoding {
        base: 0x0000_F8BF,
        width: 4,
        operand_fields: LDRH_LITERAL_W_FIELDS,
    },
    operands: LDRH_LITERAL_W_OPERANDS,
    setup: setup_ldrh_literal_w,
    execute: execute_thumb16,
    properties: LDRH_LITERAL_W_PROPERTIES,
};

// ---------------------------------------------------------------------------
// LDRSB_LITERAL_W — sign-extend byte, PC-relative
// ---------------------------------------------------------------------------

const LDRSB_LITERAL_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRSB_LITERAL_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

fn setup_ldrsb_literal_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm12 = ops[1] as u32;
    let init_mem = ops[2] as u8;
    let base = state.reg.literal_base_pc();
    let addr = base.wrapping_add(imm12);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrsb_literal_w: MockBus write8 must succeed");
}

fn prop_ldrsb_literal_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[2] as u8 as i8 as i32 as u32; // sign-extend byte → u32
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W literal Rt != sign_extend(memory_byte[Align(PC,4) + imm12])",
        ))
    }
}

const LDRSB_LITERAL_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_byte[Align(PC, 4) + imm12])",
        check: PropertyCheck::Custom(prop_ldrsb_literal_w_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRSB_LITERAL_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [PC, #imm12] (Thumb-32, T1 literal, sign-extend byte)",
    encoding: Encoding {
        base: 0x0000_F99F,
        width: 4,
        operand_fields: LDRSB_LITERAL_W_FIELDS,
    },
    operands: LDRSB_LITERAL_W_OPERANDS,
    setup: setup_ldrsb_literal_w,
    execute: execute_thumb16,
    properties: LDRSB_LITERAL_W_PROPERTIES,
};

// ---------------------------------------------------------------------------
// LDRSH_LITERAL_W — sign-extend halfword, PC-relative
// ---------------------------------------------------------------------------
//
// imm12 must be halfword-aligned. Encode as imm12_half at u32[27:17] (11
// bits); setup multiplies by 2. This mirrors the pattern in LDRSH_W.

const LDRSH_LITERAL_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const LDRSH_LITERAL_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 4095 },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate { min: 0, max: 65535 },
    },
];

fn setup_ldrsh_literal_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm12 = ops[1] as u32;
    let init_mem = ops[2] as u16;
    let base = state.reg.literal_base_pc();
    let addr = base.wrapping_add(imm12);
    // Byte-wise write: the address may be unaligned (full imm12 domain)
    // and MockBus write16 is aligned-only.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_literal_w: MockBus write8 must succeed");
    }
}

fn prop_ldrsh_literal_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[2] as u16 as i16 as i32 as u32; // sign-extend halfword → u32
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH.W literal Rt != sign_extend(memory_half[Align(PC,4) + imm12])",
        ))
    }
}

const LDRSH_LITERAL_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_half[Align(PC, 4) + imm12])",
        check: PropertyCheck::Custom(prop_ldrsh_literal_w_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRSH_LITERAL_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [PC, #imm12] (Thumb-32, T1 literal, sign-extend halfword)",
    encoding: Encoding {
        base: 0x0000_F9BF,
        width: 4,
        operand_fields: LDRSH_LITERAL_W_FIELDS,
    },
    operands: LDRSH_LITERAL_W_OPERANDS,
    setup: setup_ldrsh_literal_w,
    execute: execute_thumb16,
    properties: LDRSH_LITERAL_W_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 106 — MRS IPSR (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Read the IPSR (Interrupt Program Status Register, sysm = 5). IPSR
// contains only the active exception number in bits [8:0]; the rest
// of the register is reserved-zero. Since the RP2350 emulator does
// not track exception numbers (deferred per the read_special_reg
// header), MRS Rd, IPSR always returns 0.
//
// Encoding (sysm = 5):
//   hw1 = 0xF3EF (fixed)
//   hw2 = 1000 Rd 00000101  (sysm = 5 baked into base)
//   Base u32 = 0x8005_F3EF, Rd at u32 [27:24]
//
// Operation:
//   Rd = 0  (exception number not modeled)
// PC += 4. No flag updates. No state changes.

const MRS_IPSR_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_IPSR_OPERANDS: &[OperandDef] = &[OperandDef {
    name: "Rd",
    kind: OperandKind::Register { max: 12 },
}];

fn setup_mrs_ipsr(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_mrs_ipsr_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    if post.reg.r[rd] == 0 {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MRS IPSR Rd != 0 (exception number not modeled)",
        ))
    }
}

const MRS_IPSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == 0 (IPSR exception number not tracked)",
        check: PropertyCheck::Custom(prop_mrs_ipsr_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MRS_IPSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, IPSR (Thumb-32)",
    encoding: Encoding {
        base: 0x8005_F3EF,
        width: 4,
        operand_fields: MRS_IPSR_FIELDS,
    },
    operands: MRS_IPSR_OPERANDS,
    setup: setup_mrs_ipsr,
    execute: execute_thumb16,
    properties: MRS_IPSR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 107 — MRS EPSR (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Read the EPSR (Execution Program Status Register, sysm = 6). EPSR
// contains the T bit (always 1 in Thumb) and the ITSTATE bits split
// across xPSR[26:25] (ITSTATE[1:0]) and xPSR[15:10] (ITSTATE[7:2]).
//
// MRS reads `state.xpsr() & ((1 << 24) | (0x3 << 25) | (0x3F << 10))`.
// The init_rp2350_state runner contract pins it_state = 0, but this
// spec restores the bit by overriding it_state via an env operand to
// exercise the EPSR pack/unpack across non-trivial ITSTATE values.
//
// Encoding (sysm = 6):
//   hw1 = 0xF3EF (fixed)
//   hw2 = 1000 Rd 00000110
//   Base u32 = 0x8006_F3EF, Rd at u32 [27:24]
//
// Operation:
//   Rd = (1 << 24) | ((it_state & 0x03) << 25) | ((it_state >> 2) << 10)
// PC += 4. No flag updates.

const MRS_EPSR_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_EPSR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_it_high",
        // Constrain the seeded ITSTATE to leave the low 4 bits zero — those
        // mean "currently inside an IT block", which the runner contract
        // (DESIGN.md §13.7 Exclusion K) excludes. The instruction must
        // execute unconditionally; non-zero low nibble would conditionally
        // skip MRS depending on the IT cond/mask.
        kind: OperandKind::Immediate { min: 0, max: 0x0F },
    },
];

fn setup_mrs_epsr(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.it_state = (ops[1] as u8) << 4;
}

fn prop_mrs_epsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let it = pre.reg.it_state as u32;
    let expected = (1u32 << 24) | ((it & 0x03) << 25) | (((it >> 2) & 0x3F) << 10);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MRS EPSR Rd != T bit | ITSTATE pack"))
    }
}

fn prop_mrs_epsr_it_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.it_state == post.reg.it_state {
        Ok(())
    } else {
        Err(PropFailure::new("MRS must not modify ITSTATE"))
    }
}

const MRS_EPSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == T bit | ITSTATE pack(pre.it_state)",
        check: PropertyCheck::Custom(prop_mrs_epsr_result),
    },
    Property {
        name: "ITSTATE unchanged",
        check: PropertyCheck::Custom(prop_mrs_epsr_it_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MRS_EPSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, EPSR (Thumb-32)",
    encoding: Encoding {
        base: 0x8006_F3EF,
        width: 4,
        operand_fields: MRS_EPSR_FIELDS,
    },
    operands: MRS_EPSR_OPERANDS,
    setup: setup_mrs_epsr,
    execute: execute_thumb16,
    properties: MRS_EPSR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 108 — MRS xPSR (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Read the full xPSR (sysm = 3). Combines APSR (NZCV/Q/GE) + EPSR
// (T bit + ITSTATE) + IPSR (exception number, always 0 in this
// emulator). This is the most comprehensive special-register read,
// exercising the full xpsr() bit-pack pipeline.
//
// Layout (per ARMv8-M ARM):
//   bits [31:28] = N Z C V
//   bit  [27]    = Q
//   bits [26:25] = ITSTATE[1:0]
//   bit  [24]    = T   (always 1 in Thumb)
//   bits [19:16] = GE[3:0]
//   bits [15:10] = ITSTATE[7:2]
//   bits [8:0]   = exception number  (not modeled → 0)
//
// The init_it_high env operand toggles ITSTATE[7:4] across all 16
// values with ITSTATE[3:0]=0 to satisfy the IT-block-inactive runner
// contract (DESIGN.md §13.7 Exclusion K).
//
// Encoding (sysm = 3):
//   Base u32 = 0x8003_F3EF, Rd at u32 [27:24]
//
// Operation:
//   Rd = pack(N,Z,C,V,Q,GE) | (T<<24) | (ITSTATE pack) | 0 (IPSR)

const MRS_XPSR_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_XPSR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_N",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_Z",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_V",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_it_high",
        kind: OperandKind::Immediate { min: 0, max: 0x0F },
    },
];

fn setup_mrs_xpsr(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.apsr.n = ops[1] != 0;
    state.reg.apsr.z = ops[2] != 0;
    state.reg.apsr.c = ops[3] != 0;
    state.reg.apsr.v = ops[4] != 0;
    state.reg.it_state = (ops[5] as u8) << 4;
}

fn prop_mrs_xpsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let mut expected: u32 = 0;
    if pre.reg.apsr.n {
        expected |= 1 << 31;
    }
    if pre.reg.apsr.z {
        expected |= 1 << 30;
    }
    if pre.reg.apsr.c {
        expected |= 1 << 29;
    }
    if pre.reg.apsr.v {
        expected |= 1 << 28;
    }
    if pre.reg.apsr.q {
        expected |= 1 << 27;
    }
    expected |= ((pre.reg.apsr.ge & 0xF) as u32) << 16;
    expected |= 1 << 24; // T bit always set
    let it = pre.reg.it_state as u32;
    expected |= (it & 0x03) << 25;
    expected |= ((it >> 2) & 0x3F) << 10;
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MRS xPSR Rd != APSR | T | ITSTATE pack"))
    }
}

const MRS_XPSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == xpsr_bits(pre)",
        check: PropertyCheck::Custom(prop_mrs_xpsr_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MRS_XPSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, xPSR (Thumb-32)",
    encoding: Encoding {
        base: 0x8003_F3EF,
        width: 4,
        operand_fields: MRS_XPSR_FIELDS,
    },
    operands: MRS_XPSR_OPERANDS,
    setup: setup_mrs_xpsr,
    execute: execute_thumb16,
    properties: MRS_XPSR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 109 — MSR xPSR (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Write APSR via the xPSR sysm encoding (sysm = 3). Per the
// executor's write_special_reg, sysm = 0..=3 all map to a single
// APSR write path (Apsr::from_xpsr_bits). EPSR and IPSR portions of
// the value are ignored. So MSR xPSR / MSR EAPSR / MSR IAPSR have
// identical observable effect to MSR APSR.
//
// This spec exists to confirm the runner correctly threads the
// sysm = 3 encoding through to the same APSR-write semantics, and
// to extend MSR coverage beyond just sysm = 0.
//
// Encoding (sysm = 3):
//   Base u32 = 0x8803_F380, Rn at u32 [3:0]
//
// Operation:
//   post.APSR = Apsr::from_xpsr_bits(pre.Rn)
// PC += 4. Rn unchanged. ITSTATE / EPSR / IPSR untouched.

const MSR_XPSR_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_XPSR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_msr_xpsr(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
}

fn prop_msr_xpsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let v = pre.reg.r[rn];
    let exp_n = v & (1 << 31) != 0;
    let exp_z = v & (1 << 30) != 0;
    let exp_c = v & (1 << 29) != 0;
    let exp_v = v & (1 << 28) != 0;
    let exp_q = v & (1 << 27) != 0;
    let exp_ge = ((v >> 16) & 0xF) as u8;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != exp_c
        || post.reg.apsr.v != exp_v
        || post.reg.apsr.q != exp_q
        || post.reg.apsr.ge != exp_ge
    {
        return Err(PropFailure::new(
            "MSR xPSR APSR != Apsr::from_xpsr_bits(pre.Rn)",
        ));
    }
    Ok(())
}

const MSR_XPSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "post.APSR == Apsr::from_xpsr_bits(pre.Rn)",
        check: PropertyCheck::Custom(prop_msr_xpsr_result),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MSR_XPSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR xPSR, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8803_F380,
        width: 4,
        operand_fields: MSR_XPSR_FIELDS,
    },
    operands: MSR_XPSR_OPERANDS,
    setup: setup_msr_xpsr,
    execute: execute_thumb16,
    properties: MSR_XPSR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 110 — ANDS.W register form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Flag-setting variant of AND.W (Step 95). First Thumb-32 DataProcReg
// spec with S = 1, exercising the setflags path:
//   - N = bit31(result)
//   - Z = (result == 0)
//   - C = shifter_carry = pre.APSR.C  (since shift type LSL with imm5 = 0
//     returns carry_in unchanged from lsl_c)
//   - V unchanged
//
// Encoding (T1 with S=1, type=LSL imm5=0):
//   hw1 = 1110 1010 0001 Rn   = 0xEA10 + Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// Constraint: Rd != 15 — Rd=15 with S=1 dispatches as TST (no register
// write, just flag update). Restrict Rd to 0..=12.
//
// Base: u32 = 0x0000_EA10.
//
// Operation:
//   Rd = Rn & Rm
//   N, Z updated from result; C preserved (LSL 0 carry_out = pre.C); V unchanged

const ANDS_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const ANDS_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_ands_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
    state.reg.apsr.c = ops[5] != 0;
}

fn prop_ands_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) & pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ANDS.W Rd != pre.Rn & pre.Rm"))
    }
}

fn prop_ands_w_n_flag(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) & pre.reg.read_reg(rm);
    let expected = (result >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ANDS.W N != bit31(result)"))
    }
}

fn prop_ands_w_z_flag(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) & pre.reg.read_reg(rm);
    let expected = result == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ANDS.W Z != (result == 0)"))
    }
}

fn prop_ands_w_c_preserved(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    // For LSL with imm5 = 0, lsl_c returns carry_in unchanged, so
    // execute_data_proc_imm copies pre.APSR.C to post.APSR.C.
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ANDS.W C != pre.C (LSL 0 preserves shifter carry)",
        ))
    }
}

fn prop_ands_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new("ANDS.W must not modify Rn (Rd != Rn)"))
    }
}

fn prop_ands_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("ANDS.W must not modify Rm (Rd != Rm)"))
    }
}

const ANDS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn & pre.Rm",
        check: PropertyCheck::Custom(prop_ands_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_ands_w_n_flag),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_ands_w_z_flag),
    },
    Property {
        name: "C preserved (LSL 0 carry_out = pre.C)",
        check: PropertyCheck::Custom(prop_ands_w_c_preserved),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_ands_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_ands_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ANDS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ANDS.W Rd, Rn, Rm (Thumb-32, S=1)",
    encoding: Encoding {
        base: 0x0000_EA10,
        width: 4,
        operand_fields: ANDS_W_FIELDS,
    },
    operands: ANDS_W_OPERANDS,
    setup: setup_ands_w,
    execute: execute_thumb16,
    properties: ANDS_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 111 — ORRS.W / EORS.W register form (Thumb-32, S=1)
// ---------------------------------------------------------------------------
//
// Flag-setting siblings of ANDS.W (Step 110), ORR.W / EOR.W (Step 95).
//
// Encoding (T1 with S=1, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 1 Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// op4 → mnemonic:
//   0010 → ORRS.W   (Rn != 15; Rn=15 dispatches as MOVS.W)
//   0100 → EORS.W   (Rd != 15; Rd=15 dispatches as TEQ)
//
// Bases: ORRS.W = 0xEA50, EORS.W = 0xEA90.
//
// Operations (S=1, with N/Z/C update; V unchanged):
//   ORRS.W: Rd = Rn | Rm
//   EORS.W: Rd = Rn ^ Rm
// C preserved (LSL with imm5 = 0 carry_out = carry_in = pre.C).

const ORRS_EORS_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const ORRS_EORS_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_orrs_eors_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
    state.reg.apsr.c = ops[5] != 0;
}

fn prop_orrs_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) | pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORRS.W Rd != pre.Rn | pre.Rm"))
    }
}

fn prop_eors_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let expected = pre.reg.read_reg(rn) ^ pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EORS.W Rd != pre.Rn ^ pre.Rm"))
    }
}

fn prop_logic_setflags_w_n_flag_orr(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) | pre.reg.read_reg(rm);
    let expected = (result >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORRS.W N != bit31(result)"))
    }
}

fn prop_logic_setflags_w_z_flag_orr(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) | pre.reg.read_reg(rm);
    let expected = result == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORRS.W Z != (result == 0)"))
    }
}

fn prop_logic_setflags_w_n_flag_eor(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) ^ pre.reg.read_reg(rm);
    let expected = (result >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EORS.W N != bit31(result)"))
    }
}

fn prop_logic_setflags_w_z_flag_eor(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) ^ pre.reg.read_reg(rm);
    let expected = result == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EORS.W Z != (result == 0)"))
    }
}

fn prop_logic_setflags_w_c_preserved(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORRS.W/EORS.W C != pre.C (LSL 0 preserves shifter carry)",
        ))
    }
}

fn prop_logic_setflags_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORRS.W/EORS.W must not modify Rn (Rd != Rn)",
        ))
    }
}

fn prop_logic_setflags_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORRS.W/EORS.W must not modify Rm (Rd != Rm)",
        ))
    }
}

const ORRS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn | pre.Rm",
        check: PropertyCheck::Custom(prop_orrs_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_n_flag_orr),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_z_flag_orr),
    },
    Property {
        name: "C preserved",
        check: PropertyCheck::Custom(prop_logic_setflags_w_c_preserved),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EORS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.Rn ^ pre.Rm",
        check: PropertyCheck::Custom(prop_eors_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_n_flag_eor),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_z_flag_eor),
    },
    Property {
        name: "C preserved",
        check: PropertyCheck::Custom(prop_logic_setflags_w_c_preserved),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_logic_setflags_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ORRS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORRS.W Rd, Rn, Rm (Thumb-32, S=1)",
    encoding: Encoding {
        base: 0x0000_EA50,
        width: 4,
        operand_fields: ORRS_EORS_W_FIELDS,
    },
    operands: ORRS_EORS_W_OPERANDS,
    setup: setup_orrs_eors_w,
    execute: execute_thumb16,
    properties: ORRS_W_PROPERTIES,
};

pub const EORS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "EORS.W Rd, Rn, Rm (Thumb-32, S=1)",
    encoding: Encoding {
        base: 0x0000_EA90,
        width: 4,
        operand_fields: ORRS_EORS_W_FIELDS,
    },
    operands: ORRS_EORS_W_OPERANDS,
    setup: setup_orrs_eors_w,
    execute: execute_thumb16,
    properties: EORS_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 112 — ADDS.W / SUBS.W register form (Thumb-32, S=1)
// ---------------------------------------------------------------------------
//
// Flag-setting arithmetic siblings of ADD.W / SUB.W (Step 97). Full
// NZCV updates from AddWithCarry — the first Thumb-32 specs that
// exercise both C and V flag computation.
//
// Encoding (T3, S=1, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 1 Rn
//   hw2 = 0 000 Rd 00 00 Rm
//
// op4 → mnemonic:
//   1000 → ADDS.W   (Rn != 15, Rd != 15; otherwise CMN)
//   1101 → SUBS.W   (Rn != 15, Rd != 15; otherwise CMP)
//
// Bases: ADDS.W = 0xEB10, SUBS.W = 0xEBB0.
//
// Operations (S=1, full NZCV update):
//   ADDS.W: (Rd, C, V) = AddWithCarry(Rn, Rm, false)
//   SUBS.W: (Rd, C, V) = AddWithCarry(Rn, !Rm, true)
// N = bit31(Rd), Z = (Rd == 0).

const ADDS_SUBS_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const ADDS_SUBS_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_adds_subs_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_adds_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADDS.W Rd != AddWithCarry(Rn, Rm, false).result",
        ))
    }
}

fn prop_adds_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    let expected = (r >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS.W N != bit31(result)"))
    }
}

fn prop_adds_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    let expected = r == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS.W Z != (result == 0)"))
    }
}

fn prop_adds_w_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (_, expected, _) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    if post.reg.apsr.c == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS.W C != AddWithCarry carry"))
    }
}

fn prop_adds_w_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (_, _, expected) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    if post.reg.apsr.v == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS.W V != AddWithCarry overflow"))
    }
}

fn prop_subs_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUBS.W Rd != AddWithCarry(Rn, !Rm, true).result",
        ))
    }
}

fn prop_subs_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    let expected = (r >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS.W N != bit31(result)"))
    }
}

fn prop_subs_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    let expected = r == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS.W Z != (result == 0)"))
    }
}

fn prop_subs_w_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (_, expected, _) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    if post.reg.apsr.c == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS.W C != AddWithCarry carry"))
    }
}

fn prop_subs_w_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (_, _, expected) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    if post.reg.apsr.v == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS.W V != AddWithCarry overflow"))
    }
}

fn prop_arith_setflags_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    if rd == rn {
        return Ok(());
    }
    if post.reg.read_reg(rn) == pre.reg.read_reg(rn) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADDS.W/SUBS.W must not modify Rn (Rd != Rn)",
        ))
    }
}

fn prop_arith_setflags_w_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[2] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADDS.W/SUBS.W must not modify Rm (Rd != Rm)",
        ))
    }
}

const ADDS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + Rm (wrapping)",
        check: PropertyCheck::Custom(prop_adds_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_adds_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_adds_w_z),
    },
    Property {
        name: "C == unsigned_carry(Rn + Rm)",
        check: PropertyCheck::Custom(prop_adds_w_c),
    },
    Property {
        name: "V == signed_overflow(Rn + Rm)",
        check: PropertyCheck::Custom(prop_adds_w_v),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_setflags_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_arith_setflags_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUBS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - Rm (wrapping)",
        check: PropertyCheck::Custom(prop_subs_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_subs_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_subs_w_z),
    },
    Property {
        name: "C == !borrow(Rn - Rm)",
        check: PropertyCheck::Custom(prop_subs_w_c),
    },
    Property {
        name: "V == signed_overflow(Rn - Rm)",
        check: PropertyCheck::Custom(prop_subs_w_v),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_setflags_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_arith_setflags_w_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADDS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS.W Rd, Rn, Rm (Thumb-32, S=1)",
    encoding: Encoding {
        base: 0x0000_EB10,
        width: 4,
        operand_fields: ADDS_SUBS_W_FIELDS,
    },
    operands: ADDS_SUBS_W_OPERANDS,
    setup: setup_adds_subs_w,
    execute: execute_thumb16,
    properties: ADDS_W_PROPERTIES,
};

pub const SUBS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS.W Rd, Rn, Rm (Thumb-32, S=1)",
    encoding: Encoding {
        base: 0x0000_EBB0,
        width: 4,
        operand_fields: ADDS_SUBS_W_FIELDS,
    },
    operands: ADDS_SUBS_W_OPERANDS,
    setup: setup_adds_subs_w,
    execute: execute_thumb16,
    properties: SUBS_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 113 — CMN.W / CMP.W register form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Flag-only arithmetic compares — companions to the Thumb-16 CMN/CMP.
// Encoded as ADDS.W / SUBS.W with Rd = 15 (which the decoder
// dispatches as Cmn / Cmp).
//
// Encoding (T2, S=1, Rd=15 baked, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 1 Rn
//   hw2 = 0 000 1111 00 00 Rm
//
// op4 → mnemonic:
//   1000 → CMN.W   (decoder: ADDS dispatches as CMN when Rd=15 & S=1)
//   1101 → CMP.W   (decoder: SUBS dispatches as CMP when Rd=15 & S=1)
//
// Bases (u32, hw2 = 0x0F00 with Rd=15 baked in):
//   CMN.W: 0x0F00_EB10
//   CMP.W: 0x0F00_EBB0
//
// Operations (full NZCV update, no register write):
//   CMN.W: NZCV from AddWithCarry(Rn, Rm, false)
//   CMP.W: NZCV from AddWithCarry(Rn, !Rm, true)

const CMN_CMP_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const CMN_CMP_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_cmn_cmp_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    state.reg.write_reg(rn, ops[2] as u32);
    state.reg.write_reg(rm, ops[3] as u32);
}

fn prop_cmn_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    let expected = (r >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMN.W N != bit31(Rn + Rm)"))
    }
}

fn prop_cmn_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    let expected = r == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMN.W Z != (Rn + Rm == 0)"))
    }
}

fn prop_cmn_w_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (_, expected, _) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    if post.reg.apsr.c == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMN.W C != unsigned_carry(Rn + Rm)"))
    }
}

fn prop_cmn_w_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (_, _, expected) = add_with_carry_u32(pre.reg.read_reg(rn), pre.reg.read_reg(rm), false);
    if post.reg.apsr.v == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMN.W V != signed_overflow(Rn + Rm)"))
    }
}

fn prop_cmp_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    let expected = (r >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMP.W N != bit31(Rn - Rm)"))
    }
}

fn prop_cmp_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (r, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    let expected = r == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMP.W Z != (Rn - Rm == 0)"))
    }
}

fn prop_cmp_w_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (_, expected, _) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    if post.reg.apsr.c == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMP.W C != !borrow(Rn - Rm)"))
    }
}

fn prop_cmp_w_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let (_, _, expected) = add_with_carry_u32(pre.reg.read_reg(rn), !pre.reg.read_reg(rm), true);
    if post.reg.apsr.v == expected {
        Ok(())
    } else {
        Err(PropFailure::new("CMP.W V != signed_overflow(Rn - Rm)"))
    }
}

const CMN_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn + Rm)",
        check: PropertyCheck::Custom(prop_cmn_w_n),
    },
    Property {
        name: "Z == (Rn + Rm == 0)",
        check: PropertyCheck::Custom(prop_cmn_w_z),
    },
    Property {
        name: "C == unsigned_carry(Rn + Rm)",
        check: PropertyCheck::Custom(prop_cmn_w_c),
    },
    Property {
        name: "V == signed_overflow(Rn + Rm)",
        check: PropertyCheck::Custom(prop_cmn_w_v),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const CMP_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn - Rm)",
        check: PropertyCheck::Custom(prop_cmp_w_n),
    },
    Property {
        name: "Z == (Rn - Rm == 0)",
        check: PropertyCheck::Custom(prop_cmp_w_z),
    },
    Property {
        name: "C == !borrow(Rn - Rm)",
        check: PropertyCheck::Custom(prop_cmp_w_c),
    },
    Property {
        name: "V == signed_overflow(Rn - Rm)",
        check: PropertyCheck::Custom(prop_cmp_w_v),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const CMN_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN.W Rn, Rm (Thumb-32, flag-only)",
    encoding: Encoding {
        base: 0x0F00_EB10,
        width: 4,
        operand_fields: CMN_CMP_W_FIELDS,
    },
    operands: CMN_CMP_W_OPERANDS,
    setup: setup_cmn_cmp_w,
    execute: execute_thumb16,
    properties: CMN_W_PROPERTIES,
};

pub const CMP_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP.W Rn, Rm (Thumb-32, flag-only)",
    encoding: Encoding {
        base: 0x0F00_EBB0,
        width: 4,
        operand_fields: CMN_CMP_W_FIELDS,
    },
    operands: CMN_CMP_W_OPERANDS,
    setup: setup_cmn_cmp_w,
    execute: execute_thumb16,
    properties: CMP_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 114 — TST.W / TEQ.W register form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Flag-only logical compares — Thumb-32 wide companions to Thumb-16
// TST. Encoded as ANDS.W / EORS.W with Rd = 15 (decoder dispatches
// as Tst / Teq).
//
// Encoding (T2, S=1, Rd=15 baked, type=LSL imm5=0):
//   hw1 = 1110 1010 op4 1 Rn
//   hw2 = 0 000 1111 00 00 Rm
//
// op4 → mnemonic:
//   0000 → TST.W   (ANDS dispatches as TST when Rd=15 & S=1)
//   0100 → TEQ.W   (EORS dispatches as TEQ when Rd=15 & S=1)
//
// Bases (u32, hw2 = 0x0F00 with Rd=15 baked in):
//   TST.W: 0x0F00_EA10
//   TEQ.W: 0x0F00_EA90
//
// Operations (N/Z update, C preserved via LSL 0, V unchanged, no
// register write):
//   TST.W: result = Rn AND Rm
//   TEQ.W: result = Rn XOR Rm

const TST_TEQ_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const TST_TEQ_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_tst_teq_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    state.reg.write_reg(rn, ops[2] as u32);
    state.reg.write_reg(rm, ops[3] as u32);
    state.reg.apsr.c = ops[4] != 0;
}

fn prop_tst_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let result = pre.reg.read_reg(rn) & pre.reg.read_reg(rm);
    let expected = (result >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("TST.W N != bit31(Rn & Rm)"))
    }
}

fn prop_tst_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let result = pre.reg.read_reg(rn) & pre.reg.read_reg(rm);
    let expected = result == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("TST.W Z != (Rn & Rm == 0)"))
    }
}

fn prop_teq_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let result = pre.reg.read_reg(rn) ^ pre.reg.read_reg(rm);
    let expected = (result >> 31) != 0;
    if post.reg.apsr.n == expected {
        Ok(())
    } else {
        Err(PropFailure::new("TEQ.W N != bit31(Rn ^ Rm)"))
    }
}

fn prop_teq_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let result = pre.reg.read_reg(rn) ^ pre.reg.read_reg(rm);
    let expected = result == 0;
    if post.reg.apsr.z == expected {
        Ok(())
    } else {
        Err(PropFailure::new("TEQ.W Z != (Rn ^ Rm == 0)"))
    }
}

fn prop_tst_teq_w_c_preserved(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "TST.W/TEQ.W C != pre.C (LSL 0 preserves shifter carry)",
        ))
    }
}

const TST_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn & Rm)",
        check: PropertyCheck::Custom(prop_tst_w_n),
    },
    Property {
        name: "Z == (Rn & Rm == 0)",
        check: PropertyCheck::Custom(prop_tst_w_z),
    },
    Property {
        name: "C preserved",
        check: PropertyCheck::Custom(prop_tst_teq_w_c_preserved),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const TEQ_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn ^ Rm)",
        check: PropertyCheck::Custom(prop_teq_w_n),
    },
    Property {
        name: "Z == (Rn ^ Rm == 0)",
        check: PropertyCheck::Custom(prop_teq_w_z),
    },
    Property {
        name: "C preserved",
        check: PropertyCheck::Custom(prop_tst_teq_w_c_preserved),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const TST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST.W Rn, Rm (Thumb-32, flag-only)",
    encoding: Encoding {
        base: 0x0F00_EA10,
        width: 4,
        operand_fields: TST_TEQ_W_FIELDS,
    },
    operands: TST_TEQ_W_OPERANDS,
    setup: setup_tst_teq_w,
    execute: execute_thumb16,
    properties: TST_W_PROPERTIES,
};

pub const TEQ_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "TEQ.W Rn, Rm (Thumb-32, flag-only)",
    encoding: Encoding {
        base: 0x0F00_EA90,
        width: 4,
        operand_fields: TST_TEQ_W_FIELDS,
    },
    operands: TST_TEQ_W_OPERANDS,
    setup: setup_tst_teq_w,
    execute: execute_thumb16,
    properties: TEQ_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 115 — PLI imm T3 preload-instruction hint (M33-only)
// ---------------------------------------------------------------------------
//
// Companion to Step 86's PLD imm T3. PLI is the "Preload Instruction"
// hint — like PLD but with S = 1 in the encoding. The decoder maps
// both to DecodedInsn::PreloadHint, so the executor treats them
// identically as no-ops. The spec confirms the runner can drive the
// PLI encoding through fetch+decode+execute without disturbing
// architectural state.
//
// Encoding (T3):
//   hw1 = 1111 1001 0001 Rn   (S=1, U=1, size=00, L=1)
//   hw2 = 1111 imm12          (Rt=15 baked in, encoding the hint)
//
// In u32: Rn at [3:0], imm12 at [27:16], Rt=15 baked at u32 [31:28].
// Base: 0xF000_F990.

const PLI_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[BitRange { lsb: 16, width: 12 }],
    },
];

const PLI_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0xFFF },
    },
];

fn setup_pli(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_pli_no_state_change(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.r != post.reg.r {
        return Err(PropFailure::new("PLI must not modify any GPR"));
    }
    if pre.reg.sp_main != post.reg.sp_main || pre.reg.sp_process != post.reg.sp_process {
        return Err(PropFailure::new("PLI must not modify SP (either bank)"));
    }
    if pre.reg.lr != post.reg.lr {
        return Err(PropFailure::new("PLI must not modify LR"));
    }
    Ok(())
}

const PLI_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs/SP/LR unchanged (PLI is a hint)",
        check: PropertyCheck::Custom(prop_pli_no_state_change),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const PLI_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "PLI [Rn, #imm12] (Thumb-2, T3)",
    encoding: Encoding {
        base: 0xF000_F990,
        width: 4,
        operand_fields: PLI_FIELDS,
    },
    operands: PLI_OPERANDS,
    setup: setup_pli,
    execute: execute_thumb16,
    properties: PLI_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 116 — MOV (immediate) T2 wide-form (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// First Thumb-32 DataProcModImm spec — exercises the
// modified-immediate (ThumbExpandImm) encoding pipeline.
//
// MOV (immediate) T2 is encoded as ORR-immediate with Rn = 15 (the
// decoder's data_proc_op_from_op4 dispatches op4=0010 with rn=15
// to MOV).
//
// Encoding (T2):
//   hw1 = 11110 i 0 op4 S Rn         (X=0 modified imm; S=0 no flags)
//   hw2 = 0 imm3 Rd imm8
//   imm12 = i : imm3 : imm8
//
// With op4 = 0010, S = 0, Rn = 15 baked: hw1 = 0xF04F.
// hw2 base = 0x0000.
// u32 base = 0x0000_F04F.
//
// Variable bits (operand layout):
//   - Rd at u32 [27:24]
//   - i at u32 bit 10        (imm12[11])
//   - imm3 at u32 [30:28]    (imm12[10:8])
//   - imm8 at u32 [23:16]    (imm12[7:0])
//
// Operand domain: imm12 in 0..=0x3FF restricts the top 2 bits to 0,
// so ThumbExpandImm uses the byte-replication pattern (4 sub-cases by
// imm12[9:8]):
//   00 → byte
//   01 → byte:0:byte:0   (= byte | (byte << 16))
//   10 → 0:byte:0:byte   (= (byte << 8) | (byte << 24))
//   11 → byte:byte:byte:byte
// In all four sub-cases carry_out = carry_in (irrelevant for S=0).
//
// Operation:
//   Rd = ThumbExpandImm(imm12)
// No flag updates. PC += 4.

const MOV_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "imm12",
        // MSB-first: imm12[11] (i) → bit 10; imm12[10:8] (imm3) → [30:28];
        // imm12[7:0] (imm8) → [23:16].
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const MOV_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        // 0..=0x3FF restricts imm12[11:10] = 00, giving the four
        // byte-replication sub-cases of ThumbExpandImm.
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
];

fn setup_mov_imm_w(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

#[inline]
fn thumb_expand_imm_simple(imm12: u32) -> u32 {
    // Mirrors decode::thumb_expand_imm_c for imm12[11:10] = 00 case.
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

fn prop_mov_imm_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let imm12 = ops[1] as u32;
    let expected = thumb_expand_imm_simple(imm12);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MOV.W imm Rd != ThumbExpandImm(imm12)"))
    }
}

const MOV_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_mov_imm_w_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MOV_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOV.W Rd, #imm12 (Thumb-32, T2 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F04F,
        width: 4,
        operand_fields: MOV_IMM_W_FIELDS,
    },
    operands: MOV_IMM_W_OPERANDS,
    setup: setup_mov_imm_w,
    execute: execute_thumb16,
    properties: MOV_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 117 — MVN.W imm12 T1 modified-immediate (M33-only)
// ---------------------------------------------------------------------------
//
// Companion to Step 116's MOV.W imm12. MVN (immediate) is encoded as
// ORN-immediate with Rn = 15 (the decoder's data_proc_op_from_op4
// dispatches op4=0011 with rn=15 to MVN).
//
// Encoding (T1):
//   hw1 = 11110 i 0 0011 0 1111  = 0xF06F   (Rn=15 baked, S=0)
//   hw2 = 0 imm3 Rd imm8
//   imm12 = i : imm3 : imm8
//
// Same imm12 operand-domain restriction as MOV_IMM_W: imm12[11:10] = 00
// so ThumbExpandImm uses the byte-replication pattern (4 sub-cases by
// imm12[9:8]) and carry_out = carry_in.
//
// Operation:
//   Rd = NOT(ThumbExpandImm(imm12))
// No flag updates. PC += 4.

const MVN_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const MVN_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
];

fn setup_mvn_imm_w(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

#[inline]
fn thumb_expand_imm_simple_mvn(imm12: u32) -> u32 {
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

fn prop_mvn_imm_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let imm12 = ops[1] as u32;
    let expected = !thumb_expand_imm_simple_mvn(imm12);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MVN.W imm Rd != NOT(ThumbExpandImm(imm12))",
        ))
    }
}

const MVN_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == NOT(ThumbExpandImm(imm12))",
        check: PropertyCheck::Custom(prop_mvn_imm_w_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MVN_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVN.W Rd, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F06F,
        width: 4,
        operand_fields: MVN_IMM_W_FIELDS,
    },
    operands: MVN_IMM_W_OPERANDS,
    setup: setup_mvn_imm_w,
    execute: execute_thumb16,
    properties: MVN_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 118 — AND.W / ORR.W / EOR.W imm12 modified-immediate (3 specs)
// ---------------------------------------------------------------------------
//
// Logical Thumb-32 register-with-immediate forms — companions to the
// AND/ORR/EOR.W register form (Step 95). All three follow the same
// encoding pattern as MOV.W imm (Step 116) but with a variable Rn
// operand (Rn != 15 — Rn = 15 dispatches as MOV / MVN / no-such-EOR
// per the decoder's data_proc_op_from_op4).
//
// Encoding (T1, modified-immediate, S=0, X=0):
//   hw1 = 11110 i 0 op4 0 Rn
//   hw2 = 0 imm3 Rd imm8
//   imm12 = i : imm3 : imm8
//
// op4 → mnemonic:
//   0000 → AND.W   (Rd != 15 || S=0; with S=1 && Rd=15 → TST)
//   0010 → ORR.W   (Rn != 15; Rn=15 → MOV)
//   0100 → EOR.W   (Rd != 15 || S=0; with S=1 && Rd=15 → TEQ)
//
// Bases (u32, S=0, Rn variable):
//   AND.W:  0x0000_F000
//   ORR.W:  0x0000_F040
//   EOR.W:  0x0000_F080
//
// Same imm12 operand-domain restriction as MOV_IMM_W: imm12[11:10] = 00,
// byte-replication pattern; carry_out = carry_in.
//
// Operations (S=0, no flag updates):
//   AND.W:  Rd = Rn & ThumbExpandImm(imm12)
//   ORR.W:  Rd = Rn | ThumbExpandImm(imm12)
//   EOR.W:  Rd = Rn ^ ThumbExpandImm(imm12)

const LOGIC_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const LOGIC_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_logic_imm_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[3] as u32;
}

#[inline]
fn thumb_expand_imm_simple_logic(imm12: u32) -> u32 {
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

fn prop_and_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.r[rn] & thumb_expand_imm_simple_logic(imm12);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AND.W imm Rd != Rn & ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_orr_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.r[rn] | thumb_expand_imm_simple_logic(imm12);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORR.W imm Rd != Rn | ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_eor_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.r[rn] ^ thumb_expand_imm_simple_logic(imm12);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "EOR.W imm Rd != Rn ^ ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_logic_imm_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    if rd == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "logic.W imm must not modify Rn (Rd != Rn)",
        ))
    }
}

const AND_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_and_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORR_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_orr_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EOR_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn ^ ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_eor_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const AND_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "AND.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F000,
        width: 4,
        operand_fields: LOGIC_IMM_W_FIELDS,
    },
    operands: LOGIC_IMM_W_OPERANDS,
    setup: setup_logic_imm_w,
    execute: execute_thumb16,
    properties: AND_IMM_W_PROPERTIES,
};

pub const ORR_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORR.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F040,
        width: 4,
        operand_fields: LOGIC_IMM_W_FIELDS,
    },
    operands: LOGIC_IMM_W_OPERANDS,
    setup: setup_logic_imm_w,
    execute: execute_thumb16,
    properties: ORR_IMM_W_PROPERTIES,
};

pub const EOR_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "EOR.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F080,
        width: 4,
        operand_fields: LOGIC_IMM_W_FIELDS,
    },
    operands: LOGIC_IMM_W_OPERANDS,
    setup: setup_logic_imm_w,
    execute: execute_thumb16,
    properties: EOR_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 119 — BIC.W / ADD.W / SUB.W imm12 modified-immediate (3 specs)
// ---------------------------------------------------------------------------
//
// Three more Thumb-32 modified-immediate forms — completes the logic
// family (BIC.W) and extends to arithmetic (ADD.W, SUB.W). Same
// encoding shape as MOV/MVN/AND/ORR/EOR.W imm: hw1[15:11]=11110,
// bit 9 = 0 (X=0 modified-imm), op4 in bits 8:5, S in bit 4, Rn in
// bits 3:0; hw2 = 0:imm3:Rd:imm8.
//
// op4 → mnemonic:
//   0001 → BIC.W   (Rd = Rn AND NOT(imm))
//   1000 → ADD.W   (Rd = Rn + imm; with Rd=15 && S=1 → CMN)
//   1101 → SUB.W   (Rd = Rn - imm; with Rd=15 && S=1 → CMP)
//
// Bases (u32, S=0, Rn variable):
//   BIC.W imm12: 0x0000_F020
//   ADD.W imm12: 0x0000_F100
//   SUB.W imm12: 0x0000_F1A0
//
// Same imm12 operand-domain restriction as MOV/MVN/AND/ORR/EOR.W imm
// (imm12[11:10] = 00, byte-replication patterns; rotation sub-cases
// deferred).
//
// Operations (S=0, no flag updates):
//   BIC.W:  Rd = Rn & !ThumbExpandImm(imm12)
//   ADD.W:  Rd = Rn + ThumbExpandImm(imm12)  (wrapping)
//   SUB.W:  Rd = Rn - ThumbExpandImm(imm12)  (wrapping)

const ARITH_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const ARITH_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_arith_imm_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[3] as u32;
}

#[inline]
fn thumb_expand_imm_simple_arith(imm12: u32) -> u32 {
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

fn prop_bic_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.r[rn] & !thumb_expand_imm_simple_arith(imm12);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BIC.W imm Rd != Rn & !ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_add_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(thumb_expand_imm_simple_arith(imm12));
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADD.W imm Rd != Rn + ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_sub_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(thumb_expand_imm_simple_arith(imm12));
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUB.W imm Rd != Rn - ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_arith_imm_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    if rd == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BIC/ADD/SUB.W imm must not modify Rn (Rd != Rn)",
        ))
    }
}

const BIC_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & !ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_bic_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ADD_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + ThumbExpandImm(imm12) (wrapping)",
        check: PropertyCheck::Custom(prop_add_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUB_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - ThumbExpandImm(imm12) (wrapping)",
        check: PropertyCheck::Custom(prop_sub_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const BIC_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "BIC.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F020,
        width: 4,
        operand_fields: ARITH_IMM_W_FIELDS,
    },
    operands: ARITH_IMM_W_OPERANDS,
    setup: setup_arith_imm_w,
    execute: execute_thumb16,
    properties: BIC_IMM_W_PROPERTIES,
};

pub const ADD_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD.W Rd, Rn, #imm12 (Thumb-32, T3 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F100,
        width: 4,
        operand_fields: ARITH_IMM_W_FIELDS,
    },
    operands: ARITH_IMM_W_OPERANDS,
    setup: setup_arith_imm_w,
    execute: execute_thumb16,
    properties: ADD_IMM_W_PROPERTIES,
};

pub const SUB_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB.W Rd, Rn, #imm12 (Thumb-32, T3 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F1A0,
        width: 4,
        operand_fields: ARITH_IMM_W_FIELDS,
    },
    operands: ARITH_IMM_W_OPERANDS,
    setup: setup_arith_imm_w,
    execute: execute_thumb16,
    properties: SUB_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 120 — ADC/SBC/RSB.W imm12 modified-immediate (3 specs)
// ---------------------------------------------------------------------------
//
// Carry-aware and reversed arithmetic Thumb-32 modified-immediate
// forms — completing the arithmetic family alongside ADD/SUB.W imm.
//
// op4 → mnemonic:
//   1010 → ADC.W   (Rd = AddWithCarry(Rn, imm, pre.C))
//   1011 → SBC.W   (Rd = AddWithCarry(Rn, !imm, pre.C))
//   1110 → RSB.W   (Rd = AddWithCarry(!Rn, imm, true) = imm - Rn)
//
// Bases (u32, S=0, Rn variable):
//   ADC.W imm12: 0x0000_F140
//   SBC.W imm12: 0x0000_F160
//   RSB.W imm12: 0x0000_F1C0
//
// Same imm12 operand-domain restriction as the rest of the
// modified-imm family (imm12[11:10] = 00, byte-replication patterns).
//
// ADC/SBC depend on pre.APSR.C, so init_C env operand toggles carry
// polarity; RSB has fixed carry_in = true regardless of pre.C.

const ADC_SBC_RSB_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const ADC_SBC_RSB_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_adc_sbc_rsb_imm_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[3] as u32;
    state.reg.apsr.c = ops[4] != 0;
}

#[inline]
fn thumb_expand_imm_simple_arith2(imm12: u32) -> u32 {
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

fn prop_adc_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm = thumb_expand_imm_simple_arith2(ops[2] as u32);
    let (expected, _, _) = add_with_carry_u32(pre.reg.r[rn], imm, pre.reg.apsr.c);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W imm Rd != AddWithCarry(Rn, ThumbExpandImm(imm12), pre.C)",
        ))
    }
}

fn prop_sbc_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm = thumb_expand_imm_simple_arith2(ops[2] as u32);
    let (expected, _, _) = add_with_carry_u32(pre.reg.r[rn], !imm, pre.reg.apsr.c);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBC.W imm Rd != AddWithCarry(Rn, !ThumbExpandImm(imm12), pre.C)",
        ))
    }
}

fn prop_rsb_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm = thumb_expand_imm_simple_arith2(ops[2] as u32);
    let expected = imm.wrapping_sub(pre.reg.r[rn]);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "RSB.W imm Rd != ThumbExpandImm(imm12) - Rn",
        ))
    }
}

fn prop_adc_sbc_rsb_imm_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    if rd == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC/SBC/RSB.W imm must not modify Rn (Rd != Rn)",
        ))
    }
}

const ADC_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, imm, pre.C)",
        check: PropertyCheck::Custom(prop_adc_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_rsb_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SBC_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, !imm, pre.C)",
        check: PropertyCheck::Custom(prop_sbc_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_rsb_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const RSB_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == imm - Rn (wrapping)",
        check: PropertyCheck::Custom(prop_rsb_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_rsb_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADC_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADC.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F140,
        width: 4,
        operand_fields: ADC_SBC_RSB_IMM_W_FIELDS,
    },
    operands: ADC_SBC_RSB_IMM_W_OPERANDS,
    setup: setup_adc_sbc_rsb_imm_w,
    execute: execute_thumb16,
    properties: ADC_IMM_W_PROPERTIES,
};

pub const SBC_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBC.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F160,
        width: 4,
        operand_fields: ADC_SBC_RSB_IMM_W_FIELDS,
    },
    operands: ADC_SBC_RSB_IMM_W_OPERANDS,
    setup: setup_adc_sbc_rsb_imm_w,
    execute: execute_thumb16,
    properties: SBC_IMM_W_PROPERTIES,
};

pub const RSB_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSB.W Rd, Rn, #imm12 (Thumb-32, T2 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F1C0,
        width: 4,
        operand_fields: ADC_SBC_RSB_IMM_W_FIELDS,
    },
    operands: ADC_SBC_RSB_IMM_W_OPERANDS,
    setup: setup_adc_sbc_rsb_imm_w,
    execute: execute_thumb16,
    properties: RSB_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 121 — TST/TEQ/CMN/CMP.W imm12 modified-immediate (4 specs)
// ---------------------------------------------------------------------------
//
// Flag-only compare Thumb-32 modified-immediate forms — Rd = 15
// dispatches as TST/TEQ/CMN/CMP for op4 = 0000/0100/1000/1101 with
// S = 1.
//
// op4 → mnemonic:
//   0000 → TST.W   (result = Rn & imm; NZC update, V unchanged)
//   0100 → TEQ.W   (result = Rn ^ imm; NZC update, V unchanged)
//   1000 → CMN.W   (NZCV from AddWithCarry(Rn, imm, false))
//   1101 → CMP.W   (NZCV from AddWithCarry(Rn, !imm, true))
//
// Bases (u32, S=1, Rd=15 baked in hw2[11:8] = 1111):
//   TST.W imm12: 0x0F00_F010
//   TEQ.W imm12: 0x0F00_F090
//   CMN.W imm12: 0x0F00_F110
//   CMP.W imm12: 0x0F00_F1B0
//
// Same imm12 operand-domain restriction as the rest of the modified-imm
// family (imm12[11:10] = 00, byte-replication patterns). For TST/TEQ
// with top2=0, ThumbExpandImm carry_out = carry_in = pre.C, so the
// C flag is preserved.

const COMPARE_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const COMPARE_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_compare_imm_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[2] as u32;
    state.reg.apsr.c = ops[3] != 0;
}

#[inline]
fn thumb_expand_imm_simple_cmp(imm12: u32) -> u32 {
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

fn prop_tst_imm_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let imm = thumb_expand_imm_simple_cmp(ops[1] as u32);
    let result = pre.reg.r[rn] & imm;
    if post.reg.apsr.n == ((result >> 31) != 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TST.W imm N != bit31(Rn & imm)"))
    }
}

fn prop_tst_imm_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let imm = thumb_expand_imm_simple_cmp(ops[1] as u32);
    let result = pre.reg.r[rn] & imm;
    if post.reg.apsr.z == (result == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TST.W imm Z != (Rn & imm == 0)"))
    }
}

fn prop_teq_imm_w_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let imm = thumb_expand_imm_simple_cmp(ops[1] as u32);
    let result = pre.reg.r[rn] ^ imm;
    if post.reg.apsr.n == ((result >> 31) != 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TEQ.W imm N != bit31(Rn ^ imm)"))
    }
}

fn prop_teq_imm_w_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let imm = thumb_expand_imm_simple_cmp(ops[1] as u32);
    let result = pre.reg.r[rn] ^ imm;
    if post.reg.apsr.z == (result == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TEQ.W imm Z != (Rn ^ imm == 0)"))
    }
}

fn prop_tst_teq_imm_w_c_preserved(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.apsr.c == pre.reg.apsr.c {
        Ok(())
    } else {
        Err(PropFailure::new(
            "TST/TEQ.W imm C != pre.C (top2=0 ThumbExpandImm preserves C)",
        ))
    }
}

fn prop_cmn_imm_w_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let imm = thumb_expand_imm_simple_cmp(ops[1] as u32);
    let (r, c, v) = add_with_carry_u32(pre.reg.r[rn], imm, false);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMN.W imm NZCV != AddWithCarry(Rn, imm, false)",
        ));
    }
    Ok(())
}

fn prop_cmp_imm_w_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let imm = thumb_expand_imm_simple_cmp(ops[1] as u32);
    let (r, c, v) = add_with_carry_u32(pre.reg.r[rn], !imm, true);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMP.W imm NZCV != AddWithCarry(Rn, !imm, true)",
        ));
    }
    Ok(())
}

const TST_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn & imm)",
        check: PropertyCheck::Custom(prop_tst_imm_w_n),
    },
    Property {
        name: "Z == (Rn & imm == 0)",
        check: PropertyCheck::Custom(prop_tst_imm_w_z),
    },
    Property {
        name: "C preserved",
        check: PropertyCheck::Custom(prop_tst_teq_imm_w_c_preserved),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const TEQ_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn ^ imm)",
        check: PropertyCheck::Custom(prop_teq_imm_w_n),
    },
    Property {
        name: "Z == (Rn ^ imm == 0)",
        check: PropertyCheck::Custom(prop_teq_imm_w_z),
    },
    Property {
        name: "C preserved",
        check: PropertyCheck::Custom(prop_tst_teq_imm_w_c_preserved),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const CMN_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZCV == AddWithCarry(Rn, imm, false)",
        check: PropertyCheck::Custom(prop_cmn_imm_w_nzcv),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const CMP_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZCV == AddWithCarry(Rn, !imm, true)",
        check: PropertyCheck::Custom(prop_cmp_imm_w_nzcv),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const TST_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST.W Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0F00_F010,
        width: 4,
        operand_fields: COMPARE_IMM_W_FIELDS,
    },
    operands: COMPARE_IMM_W_OPERANDS,
    setup: setup_compare_imm_w,
    execute: execute_thumb16,
    properties: TST_IMM_W_PROPERTIES,
};

pub const TEQ_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "TEQ.W Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0F00_F090,
        width: 4,
        operand_fields: COMPARE_IMM_W_FIELDS,
    },
    operands: COMPARE_IMM_W_OPERANDS,
    setup: setup_compare_imm_w,
    execute: execute_thumb16,
    properties: TEQ_IMM_W_PROPERTIES,
};

pub const CMN_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN.W Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0F00_F110,
        width: 4,
        operand_fields: COMPARE_IMM_W_FIELDS,
    },
    operands: COMPARE_IMM_W_OPERANDS,
    setup: setup_compare_imm_w,
    execute: execute_thumb16,
    properties: CMN_IMM_W_PROPERTIES,
};

pub const CMP_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP.W Rn, #imm12 (Thumb-32, T2 modified-immediate)",
    encoding: Encoding {
        base: 0x0F00_F1B0,
        width: 4,
        operand_fields: COMPARE_IMM_W_FIELDS,
    },
    operands: COMPARE_IMM_W_OPERANDS,
    setup: setup_compare_imm_w,
    execute: execute_thumb16,
    properties: CMP_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 122 — LDR.W T4 negative-offset (M33-only)
// ---------------------------------------------------------------------------
//
// Companion to LDR.W T3 (Step 100), covering the T4 imm8+PUW encoding
// for the offset-addressing case with U=0 (negative offset). T3 only
// expresses positive 12-bit unsigned offsets; T4 with P=1, W=0, U=0
// gives access to subtractive offsets in [-255, 0]. Pre/post-indexed
// (W=1) variants are deferred — they require Rt != Rn at decode time
// which the operand framework can't enforce.
//
// Encoding (T4, P=1, U=0, W=0):
//   hw1 = 1111 1000 0101 Rn   (S=0, U=0, size=10 word, L=1)
//   hw2 = Rt 1 1 0 0 imm8     (bit 11=1, P=1, U=0, W=0)
//
// In u32 (hw2 << 16) | hw1:
//   - Rn at [3:0]      (4 bits)
//   - imm8 at [23:16]  (8 bits, low 2 forced 0 → word-aligned offset)
//   - Rt at [31:28]    (4 bits)
//
// Base: u32 = 0x0C00_F850.
//
// The imm8 field carries the raw 8-bit byte offset — any alignment.
// Load address is Rn - imm8.
//
// Operation:
//   Rt = memory_word[Rn - imm8]
// Rn unchanged (P=1, W=0 → offset addressing, no writeback).
// PC += 4. No flag updates.

const LDR_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const LDR_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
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

const LDR_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldr_neg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u32;
    let rn_base = state.reg.pc.wrapping_add(LDR_NEG_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldr_neg_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_neg_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDR.W (neg) Rt != memory[Rn - imm8]"))
    }
}

fn prop_ldr_neg_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (neg) must not modify Rn (T4 P=1 W=0 has no writeback)",
        ))
    }
}

const LDR_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Rn - imm8]",
        check: PropertyCheck::Custom(prop_ldr_neg_w_result),
    },
    Property {
        name: "Rn unchanged (T4 P=1 W=0 no writeback, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldr_neg_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDR_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F850,
        width: 4,
        operand_fields: LDR_NEG_W_FIELDS,
    },
    operands: LDR_NEG_W_OPERANDS,
    setup: setup_ldr_neg_w,
    execute: execute_thumb16,
    properties: LDR_NEG_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 123 — LDRB.W / LDRH.W T4 negative-offset (2 specs)
// ---------------------------------------------------------------------------
//
// Companions to LDR_NEG_W (Step 122). Same T4 encoding shape with size
// dictating byte (00) or halfword (01) load. Negative offset (U=0)
// without writeback (P=1, W=0).
//
// Encoding (T4, P=1, U=0, W=0):
//   hw1 = 1111 1000 0 0 size 1 Rn   (S=0, U=0, size, L=1)
//   hw2 = Rt 1 1 0 0 imm8           (bit 11=1, P=1, U=0, W=0)
//
// Bases (u32 = (hw2 << 16) | hw1):
//   LDRB.W (size=00): 0x0C00_F810
//   LDRH.W (size=01): 0x0C00_F830
//
// In u32:
//   - Rn at [3:0]      (4 bits)
//   - imm8 at [23:16]  (8 bits; LDRH halfword-aligns via imm8_half * 2)
//   - Rt at [31:28]    (4 bits)
//
// Operations:
//   LDRB.W: Rt = zero_extend(memory_byte[Rn - imm8])
//   LDRH.W: Rt = zero_extend(memory_halfword[Rn - imm8])  (imm8 even)
// Rn unchanged (P=1 W=0). PC += 4. No flag updates.

const LDRB_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const LDRB_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const LDRB_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrb_neg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc.wrapping_add(LDRB_NEG_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrb_neg_w: MockBus write8 must succeed");
}

fn prop_ldrb_neg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W (neg) Rt != zero_extend(memory_byte[Rn - imm8])",
        ))
    }
}

fn prop_ldrb_neg_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W (neg) must not modify Rn (T4 P=1 W=0, unless Rt == Rn)",
        ))
    }
}

const LDRB_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_byte[Rn - imm8])",
        check: PropertyCheck::Custom(prop_ldrb_neg_w_result),
    },
    Property {
        name: "Rn unchanged (T4 P=1 W=0, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrb_neg_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRB_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F810,
        width: 4,
        operand_fields: LDRB_NEG_W_FIELDS,
    },
    operands: LDRB_NEG_W_OPERANDS,
    setup: setup_ldrb_neg_w,
    execute: execute_thumb16,
    properties: LDRB_NEG_W_PROPERTIES,
};

// ===== LDRH.W T4 negative offset =====

const LDRH_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    // Full 8-bit raw byte offset field.
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const LDRH_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
];

const LDRH_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrh_neg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc.wrapping_add(LDRH_NEG_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_neg_w: MockBus write8 must succeed");
    }
}

fn prop_ldrh_neg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W (neg) Rt != zero_extend(memory_halfword[Rn - imm8])",
        ))
    }
}

fn prop_ldrh_neg_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W (neg) must not modify Rn (T4 P=1 W=0, unless Rt == Rn)",
        ))
    }
}

const LDRH_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_halfword[Rn - imm8])",
        check: PropertyCheck::Custom(prop_ldrh_neg_w_result),
    },
    Property {
        name: "Rn unchanged (T4 P=1 W=0, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrh_neg_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRH_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F830,
        width: 4,
        operand_fields: LDRH_NEG_W_FIELDS,
    },
    operands: LDRH_NEG_W_OPERANDS,
    setup: setup_ldrh_neg_w,
    execute: execute_thumb16,
    properties: LDRH_NEG_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 124 — LDRSB.W / LDRSH.W T4 negative-offset (2 specs)
// ---------------------------------------------------------------------------
//
// Signed-load companions to LDRB_NEG_W / LDRH_NEG_W (Step 123). Same
// T4 encoding shape but with S=1 (sign-extend on load). Negative offset
// (U=0) without writeback (P=1, W=0).
//
// Encoding (T4, S=1, U=0, P=1, W=0):
//   hw1 = 1111 1001 0 0 size 1 Rn   (S=1, U=0, size, L=1)
//   hw2 = Rt 1 1 0 0 imm8           (bit 11=1, P=1, U=0, W=0)
//
// Bases (u32 = (hw2 << 16) | hw1):
//   LDRSB.W (size=00): 0x0C00_F910
//   LDRSH.W (size=01): 0x0C00_F930
//
// In u32:
//   - Rn at [3:0]      (4 bits)
//   - imm8 at [23:16]  (8 bits; LDRSH halfword-aligns via imm8_half*2)
//   - Rt at [31:28]    (4 bits)
//
// Operations:
//   LDRSB.W: Rt = sign_extend(memory_byte[Rn - imm8])
//   LDRSH.W: Rt = sign_extend(memory_halfword[Rn - imm8])  (imm8 even)
// Rn unchanged (P=1 W=0). PC += 4. No flag updates.

const LDRSB_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const LDRSB_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const LDRSB_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrsb_neg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc.wrapping_add(LDRSB_NEG_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrsb_neg_w: MockBus write8 must succeed");
}

fn prop_ldrsb_neg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u8;
    let expected = (init_mem as i8) as i32 as u32;
    if post.reg.r[rt] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W (neg) Rt != sign_extend(memory_byte[Rn - imm8])",
        ))
    }
}

fn prop_ldrsb_neg_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W (neg) must not modify Rn (T4 P=1 W=0, unless Rt == Rn)",
        ))
    }
}

const LDRSB_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_byte[Rn - imm8])",
        check: PropertyCheck::Custom(prop_ldrsb_neg_w_result),
    },
    Property {
        name: "Rn unchanged (T4 P=1 W=0, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrsb_neg_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRSB_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F910,
        width: 4,
        operand_fields: LDRSB_NEG_W_FIELDS,
    },
    operands: LDRSB_NEG_W_OPERANDS,
    setup: setup_ldrsb_neg_w,
    execute: execute_thumb16,
    properties: LDRSB_NEG_W_PROPERTIES,
};

// ===== LDRSH.W T4 negative offset =====

const LDRSH_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const LDRSH_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
];

const LDRSH_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrsh_neg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc.wrapping_add(LDRSH_NEG_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_neg_w: MockBus write8 must succeed");
    }
}

fn prop_ldrsh_neg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u16;
    let expected = (init_mem as i16) as i32 as u32;
    if post.reg.r[rt] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH.W (neg) Rt != sign_extend(memory_halfword[Rn - imm8])",
        ))
    }
}

fn prop_ldrsh_neg_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH.W (neg) must not modify Rn (T4 P=1 W=0, unless Rt == Rn)",
        ))
    }
}

const LDRSH_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_halfword[Rn - imm8])",
        check: PropertyCheck::Custom(prop_ldrsh_neg_w_result),
    },
    Property {
        name: "Rn unchanged (T4 P=1 W=0, unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldrsh_neg_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRSH_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F930,
        width: 4,
        operand_fields: LDRSH_NEG_W_FIELDS,
    },
    operands: LDRSH_NEG_W_OPERANDS,
    setup: setup_ldrsh_neg_w,
    execute: execute_thumb16,
    properties: LDRSH_NEG_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 125 — STR.W / STRB.W / STRH.W T4 negative-offset (3 specs)
// ---------------------------------------------------------------------------
//
// Store-side mirror of the T4 negative-offset load family
// (LDR/LDRB/LDRH, Steps 122-123). Same hw1 shape with L=0 (store).
//
// Encoding (T4 store, S=0, U=0, P=1, W=0):
//   hw1 = 1111 1000 0 0 size 0 Rn   (S=0, U=0, size, L=0)
//   hw2 = Rt 1 1 0 0 imm8           (bit 11=1, P=1, U=0, W=0)
//
// Bases (u32 = (hw2 << 16) | hw1):
//   STR.W  (size=10, word):     0x0C00_F840
//   STRB.W (size=00, byte):     0x0C00_F800
//   STRH.W (size=01, halfword): 0x0C00_F820
//
// Operations (Rn unchanged, no writeback):
//   STR.W:  memory_word[Rn - imm8] = Rt           (imm8 word-aligned)
//   STRB.W: memory_byte[Rn - imm8] = Rt[7:0]
//   STRH.W: memory_halfword[Rn - imm8] = Rt[15:0] (imm8 halfword-aligned)
// PC += 4. No flag updates.

// ===== STR.W T4 negative offset =====

const STR_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    // Full 8-bit raw byte offset field.
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const STR_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STR_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_str_neg_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(STR_NEG_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
}

fn prop_str_neg_w_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let rn_base = pre.reg.r[rn];
    let addr = rn_base.wrapping_sub(imm8);
    let expected = pre.reg.r[rt];
    let actual = post_bus.peek_u32(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STR.W (neg) memory_word[Rn - imm8] != Rt"))
    }
}

const STR_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STR_NEG_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn - imm8] == Rt",
    check: prop_str_neg_w_mem_written,
}];

pub const STR_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F840,
        width: 4,
        operand_fields: STR_NEG_W_FIELDS,
    },
    operands: STR_NEG_W_OPERANDS,
    setup: setup_str_neg_w,
    execute: execute_thumb16,
    properties: STR_NEG_W_PROPERTIES,
};

// ===== STRB.W T4 negative offset =====

const STRB_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const STRB_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STRB_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_strb_neg_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(STRB_NEG_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
}

fn prop_strb_neg_w_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let rn_base = pre.reg.r[rn];
    let addr = rn_base.wrapping_sub(imm8);
    let expected = pre.reg.r[rt] as u8;
    let actual = post_bus.peek_u8(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRB.W (neg) memory_byte[Rn - imm8] != Rt[7:0]",
        ))
    }
}

const STRB_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STRB_NEG_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn - imm8] == Rt[7:0]",
    check: prop_strb_neg_w_mem_written,
}];

pub const STRB_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F800,
        width: 4,
        operand_fields: STRB_NEG_W_FIELDS,
    },
    operands: STRB_NEG_W_OPERANDS,
    setup: setup_strb_neg_w,
    execute: execute_thumb16,
    properties: STRB_NEG_W_PROPERTIES,
};

// ===== STRH.W T4 negative offset =====

const STRH_NEG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    // Full 8-bit raw byte offset field.
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const STRH_NEG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STRH_NEG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_strh_neg_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(STRH_NEG_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
}

fn prop_strh_neg_w_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let rn_base = pre.reg.r[rn];
    let addr = rn_base.wrapping_sub(imm8);
    let expected = pre.reg.r[rt] as u16;
    let actual = post_bus.peek_u16(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH.W (neg) memory_halfword[Rn - imm8] != Rt[15:0]",
        ))
    }
}

const STRH_NEG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STRH_NEG_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_halfword[Rn - imm8] == Rt[15:0]",
    check: prop_strh_neg_w_mem_written,
}];

pub const STRH_NEG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH.W Rt, [Rn, #-imm8] (Thumb-32, T4 negative offset)",
    encoding: Encoding {
        base: 0x0C00_F820,
        width: 4,
        operand_fields: STRH_NEG_W_FIELDS,
    },
    operands: STRH_NEG_W_OPERANDS,
    setup: setup_strh_neg_w,
    execute: execute_thumb16,
    properties: STRH_NEG_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// LDRT/STRT family — T4 P=1,U=1,W=0 unprivileged load/store (8 specs)
// ---------------------------------------------------------------------------
//
// Per ARMv7-M A7.7.66 / ARMv8-M Mainline, the T4 bit pattern with
// P=1,U=1,W=0 is "SEE LDRT": the *unprivileged* load/store family
// (LDRT/STRT/LDRBT/STRBT/LDRHT/STRHT/LDRSBT/LDRSHT), positive imm8
// offset, no writeback. These are real instructions — real M33 silicon
// executes them. Under the current privileged-only, MPU-less machine
// model their semantics are identical to the plain offset form, and the
// decoder maps them to `LoadStoreImm { index: true, wback: false }`,
// which is faithful (see THUMB32_COVERAGE.md, policy kind 1). When
// privilege/MPU modelling lands (Phase R-5), revisit with a distinct
// decode variant.
//
// Encoding (T4, P=1, U=1, W=0):
//   hw1 = 1111 100 S 0 size L Rn    (U_hw1=0 selects the T4/T2 group)
//   hw2 = Rt 1 1 1 0 imm8           (bit 11=1, P=1, U=1, W=0)
//
// Bases (u32 = (hw2 << 16) | hw1) — the NEG_W bases with hw2 U=1:
//   LDRT   (word load):   0x0E00_F850     STRT  (word store): 0x0E00_F840
//   LDRBT  (byte load):   0x0E00_F810     STRBT (byte store): 0x0E00_F800
//   LDRHT  (half load):   0x0E00_F830     STRHT (half store): 0x0E00_F820
//   LDRSBT (S=1 byte):    0x0E00_F910
//   LDRSHT (S=1 half):    0x0E00_F930
//
// Field/operand layouts are bit-identical to the `_NEG_W` family, so the
// `*_NEG_W_FIELDS` / `*_NEG_W_OPERANDS` consts are reused; only the base
// (U bit) and the offset *sign* in setup/properties differ. Word/half
// specs keep the aligned-only imm domain the `_NEG_W` family uses (the
// imm-widen pass will lift both families together).

const LDRT_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrt(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u32;
    let rn_base = state.reg.pc.wrapping_add(LDRT_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrt: MockBus write8 must succeed");
    }
}

fn setup_ldrbt(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc.wrapping_add(LDRT_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm8);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrbt: MockBus write8 must succeed");
}

fn setup_ldrht(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc.wrapping_add(LDRT_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrht: MockBus write8 must succeed");
    }
}

/// Shared Rn-stability property for the five LDRT-family loads
/// (T4 P=1 W=0 — no writeback).
fn prop_ldrt_family_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRT-family must not modify Rn (T4 P=1 W=0, unless Rt == Rn)",
        ))
    }
}

fn prop_ldrt_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDRT Rt != memory[Rn + imm8]"))
    }
}

fn prop_ldrbt_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRBT Rt != zero_extend(memory_byte[Rn + imm8])",
        ))
    }
}

fn prop_ldrht_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRHT Rt != zero_extend(memory_halfword[Rn + imm8])",
        ))
    }
}

fn prop_ldrsbt_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u8;
    let expected = (init_mem as i8) as i32 as u32;
    if post.reg.r[rt] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSBT Rt != sign_extend(memory_byte[Rn + imm8])",
        ))
    }
}

fn prop_ldrsht_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u16;
    let expected = (init_mem as i16) as i32 as u32;
    if post.reg.r[rt] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSHT Rt != sign_extend(memory_halfword[Rn + imm8])",
        ))
    }
}

macro_rules! ldrt_family_load_properties {
    ($props:ident, $result_name:expr, $result_fn:ident) => {
        const $props: &[Property<CpuState>] = &[
            Property {
                name: $result_name,
                check: PropertyCheck::Custom($result_fn),
            },
            Property {
                name: "Rn unchanged (T4 P=1 W=0, unless Rt == Rn)",
                check: PropertyCheck::Custom(prop_ldrt_family_rn_unchanged_unless_aliased),
            },
            Property {
                name: "N unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_N),
            },
            Property {
                name: "Z unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
                name: "PC advances by 4",
                check: PropertyCheck::PcAdvanceBytes(4),
            },
        ];
    };
}

ldrt_family_load_properties!(LDRT_PROPERTIES, "Rt == memory[Rn + imm8]", prop_ldrt_result);
ldrt_family_load_properties!(
    LDRBT_PROPERTIES,
    "Rt == zero_extend(memory_byte[Rn + imm8])",
    prop_ldrbt_result
);
ldrt_family_load_properties!(
    LDRHT_PROPERTIES,
    "Rt == zero_extend(memory_halfword[Rn + imm8])",
    prop_ldrht_result
);
ldrt_family_load_properties!(
    LDRSBT_PROPERTIES,
    "Rt == sign_extend(memory_byte[Rn + imm8])",
    prop_ldrsbt_result
);
ldrt_family_load_properties!(
    LDRSHT_PROPERTIES,
    "Rt == sign_extend(memory_halfword[Rn + imm8])",
    prop_ldrsht_result
);

pub const LDRT: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F850,
        width: 4,
        operand_fields: LDR_NEG_W_FIELDS,
    },
    operands: LDR_NEG_W_OPERANDS,
    setup: setup_ldrt,
    execute: execute_thumb16,
    properties: LDRT_PROPERTIES,
};

pub const LDRBT: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRBT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F810,
        width: 4,
        operand_fields: LDRB_NEG_W_FIELDS,
    },
    operands: LDRB_NEG_W_OPERANDS,
    setup: setup_ldrbt,
    execute: execute_thumb16,
    properties: LDRBT_PROPERTIES,
};

pub const LDRHT: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRHT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F830,
        width: 4,
        operand_fields: LDRH_NEG_W_FIELDS,
    },
    operands: LDRH_NEG_W_OPERANDS,
    setup: setup_ldrht,
    execute: execute_thumb16,
    properties: LDRHT_PROPERTIES,
};

pub const LDRSBT: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSBT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F910,
        width: 4,
        operand_fields: LDRSB_NEG_W_FIELDS,
    },
    operands: LDRSB_NEG_W_OPERANDS,
    setup: setup_ldrbt,
    execute: execute_thumb16,
    properties: LDRSBT_PROPERTIES,
};

pub const LDRSHT: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSHT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F930,
        width: 4,
        operand_fields: LDRSH_NEG_W_FIELDS,
    },
    operands: LDRSH_NEG_W_OPERANDS,
    setup: setup_ldrht,
    execute: execute_thumb16,
    properties: LDRSHT_PROPERTIES,
};

// --- stores: setups only seed registers, so the `_NEG_W` setups are
// --- reused verbatim; only the bus property (addr = Rn + imm) differs.

fn prop_strt_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_add(imm8);
    if post_bus.peek_u32(addr) == pre.reg.r[rt] {
        Ok(())
    } else {
        Err(PropFailure::new("STRT memory_word[Rn + imm8] != Rt"))
    }
}

fn prop_strbt_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_add(imm8);
    if post_bus.peek_u8(addr) == pre.reg.r[rt] as u8 {
        Ok(())
    } else {
        Err(PropFailure::new("STRBT memory_byte[Rn + imm8] != Rt[7:0]"))
    }
}

fn prop_strht_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_add(imm8);
    if post_bus.peek_u16(addr) == pre.reg.r[rt] as u16 {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRHT memory_halfword[Rn + imm8] != Rt[15:0]",
        ))
    }
}

pub const STRT_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn + imm8] == Rt",
    check: prop_strt_mem_written,
}];

pub const STRBT_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn + imm8] == Rt[7:0]",
    check: prop_strbt_mem_written,
}];

pub const STRHT_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_halfword[Rn + imm8] == Rt[15:0]",
    check: prop_strht_mem_written,
}];

pub const STRT: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F840,
        width: 4,
        operand_fields: STR_NEG_W_FIELDS,
    },
    operands: STR_NEG_W_OPERANDS,
    setup: setup_str_neg_w,
    execute: execute_thumb16,
    properties: STR_NEG_W_PROPERTIES,
};

pub const STRBT: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRBT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F800,
        width: 4,
        operand_fields: STRB_NEG_W_FIELDS,
    },
    operands: STRB_NEG_W_OPERANDS,
    setup: setup_strb_neg_w,
    execute: execute_thumb16,
    properties: STRB_NEG_W_PROPERTIES,
};

pub const STRHT: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRHT Rt, [Rn, #imm8] (Thumb-32, T4 P1U1W0 unprivileged)",
    encoding: Encoding {
        base: 0x0E00_F820,
        width: 4,
        operand_fields: STRH_NEG_W_FIELDS,
    },
    operands: STRH_NEG_W_OPERANDS,
    setup: setup_strh_neg_w,
    execute: execute_thumb16,
    properties: STRH_NEG_W_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 126 — MOV.W imm12 rotation case (1 spec)
// ---------------------------------------------------------------------------
//
// Companion to MOV_IMM_W (Step 116) covering the second branch of
// ThumbExpandImm — imm12[11:10] != 00 — where the immediate is the
// 8-bit value `1:imm12[6:0]` rotated right by `imm12[11:7]`.
//
// Same encoding as MOV_IMM_W (T2, op4=0010, S=0, Rn=15), only the
// operand domain differs:
//   imm12 in 0x400..=0xFFF (so imm12[11:10] != 00).
//
// shift_n = UInt(imm12[11:7])
// unrotated = 0x80 | imm12[6:0]   (bit 7 implicitly set)
// result    = ROR(unrotated, shift_n)
// (S=0 → C, N, Z, V unchanged.)

const MOV_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const MOV_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        // 0x400..=0xFFF restricts imm12[11:10] != 00, selecting the
        // ROR(0x80 | imm12[6:0], imm12[11:7]) branch of ThumbExpandImm.
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
];

fn setup_mov_imm_w_rot(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

#[inline]
fn thumb_expand_imm_rot(imm12: u32) -> u32 {
    let unrotated = 0x80 | (imm12 & 0x7F);
    let shift_n = (imm12 >> 7) & 0x1F;
    unrotated.rotate_right(shift_n)
}

fn prop_mov_imm_w_rot_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let imm12 = ops[1] as u32;
    let expected = thumb_expand_imm_rot(imm12);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MOV.W imm (rot) Rd != ROR(0x80|imm12[6:0], imm12[11:7])",
        ))
    }
}

const MOV_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == ROR(0x80 | imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_mov_imm_w_rot_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MOV_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOV.W Rd, #imm12 (Thumb-32, T2 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F04F,
        width: 4,
        operand_fields: MOV_IMM_W_ROT_FIELDS,
    },
    operands: MOV_IMM_W_ROT_OPERANDS,
    setup: setup_mov_imm_w_rot,
    execute: execute_thumb16,
    properties: MOV_IMM_W_ROT_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 127 — MVN/AND/ORR/EOR.W imm12 rotation case (4 specs)
// ---------------------------------------------------------------------------
//
// Companions to the byte-replication forms (Steps 117-118) covering the
// rotation branch of ThumbExpandImm — imm12[11:10] != 00 — for the
// logic family.
//
// All four share the existing field/operand layout with the base
// specs; only the imm12 domain (0x400..=0xFFF) and the expected-value
// computation differ.
//
//   value = ROR(0x80 | imm12[6:0], imm12[11:7])
//
//   MVN.W: Rd = !value                         (base 0x0000_F06F, Rn=15 baked)
//   AND.W: Rd = Rn & value                     (base 0x0000_F000)
//   ORR.W: Rd = Rn | value                     (base 0x0000_F040)
//   EOR.W: Rd = Rn ^ value                     (base 0x0000_F080)
//
// S=0 → no flag updates. PC += 4.

#[inline]
fn thumb_expand_imm_rot_logic(imm12: u32) -> u32 {
    let unrotated = 0x80 | (imm12 & 0x7F);
    let shift_n = (imm12 >> 7) & 0x1F;
    unrotated.rotate_right(shift_n)
}

// ===== MVN.W imm12 rotation case =====

const MVN_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const MVN_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
];

fn setup_mvn_imm_w_rot(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_mvn_imm_w_rot_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let imm12 = ops[1] as u32;
    let expected = !thumb_expand_imm_rot_logic(imm12);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MVN.W imm (rot) Rd != !ROR(0x80|imm12[6:0], imm12[11:7])",
        ))
    }
}

const MVN_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == !ROR(0x80 | imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_mvn_imm_w_rot_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MVN_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVN.W Rd, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F06F,
        width: 4,
        operand_fields: MVN_IMM_W_ROT_FIELDS,
    },
    operands: MVN_IMM_W_ROT_OPERANDS,
    setup: setup_mvn_imm_w_rot,
    execute: execute_thumb16,
    properties: MVN_IMM_W_ROT_PROPERTIES,
};

// ===== AND/ORR/EOR.W imm12 rotation case =====

const LOGIC_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const LOGIC_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_logic_imm_w_rot(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[3] as u32;
}

fn prop_and_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.r[rn] & thumb_expand_imm_rot_logic(imm12);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AND.W imm (rot) Rd != Rn & ROR(value)"))
    }
}

fn prop_orr_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.r[rn] | thumb_expand_imm_rot_logic(imm12);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORR.W imm (rot) Rd != Rn | ROR(value)"))
    }
}

fn prop_eor_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.r[rn] ^ thumb_expand_imm_rot_logic(imm12);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EOR.W imm (rot) Rd != Rn ^ ROR(value)"))
    }
}

fn prop_logic_imm_w_rot_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    if rd == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "logic.W imm (rot) must not modify Rn (Rd != Rn)",
        ))
    }
}

const AND_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & ROR(0x80 | imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_and_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_imm_w_rot_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORR_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | ROR(0x80 | imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_orr_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_imm_w_rot_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EOR_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn ^ ROR(0x80 | imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_eor_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_imm_w_rot_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const AND_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "AND.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F000,
        width: 4,
        operand_fields: LOGIC_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_IMM_W_ROT_OPERANDS,
    setup: setup_logic_imm_w_rot,
    execute: execute_thumb16,
    properties: AND_IMM_W_ROT_PROPERTIES,
};

pub const ORR_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORR.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F040,
        width: 4,
        operand_fields: LOGIC_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_IMM_W_ROT_OPERANDS,
    setup: setup_logic_imm_w_rot,
    execute: execute_thumb16,
    properties: ORR_IMM_W_ROT_PROPERTIES,
};

pub const EOR_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "EOR.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F080,
        width: 4,
        operand_fields: LOGIC_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_IMM_W_ROT_OPERANDS,
    setup: setup_logic_imm_w_rot,
    execute: execute_thumb16,
    properties: EOR_IMM_W_ROT_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 128 — BIC/ADD/SUB/ADC/SBC/RSB.W imm12 rotation case (6 specs)
// ---------------------------------------------------------------------------
//
// Rotation-branch (imm12[11:10] != 00) companions to the byte-replication
// forms (Steps 119-120) for the arithmetic / carry-aware family. Same
// encoding bases; only the imm12 domain (0x400..=0xFFF) and the expected
// computation differ.
//
//   value = ROR(0x80 | imm12[6:0], imm12[11:7])
//
//   BIC.W: Rd = Rn & !value                base 0x0000_F020
//   ADD.W: Rd = Rn + value                 base 0x0000_F100
//   SUB.W: Rd = Rn - value                 base 0x0000_F1A0
//   ADC.W: Rd = AddWithCarry(Rn, value, pre.C)  base 0x0000_F140
//   SBC.W: Rd = AddWithCarry(Rn, !value, pre.C) base 0x0000_F160
//   RSB.W: Rd = value - Rn                 base 0x0000_F1C0
//
// S=0 → no flag updates. PC += 4.

#[inline]
fn thumb_expand_imm_rot_arith(imm12: u32) -> u32 {
    let unrotated = 0x80 | (imm12 & 0x7F);
    let shift_n = (imm12 >> 7) & 0x1F;
    unrotated.rotate_right(shift_n)
}

// ===== BIC/ADD/SUB.W (no carry dep) =====

const ARITH_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const ARITH_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_arith_imm_w_rot(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[3] as u32;
}

fn prop_bic_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.r[rn] & !thumb_expand_imm_rot_arith(imm12);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BIC.W imm (rot) Rd != Rn & !ROR(value)"))
    }
}

fn prop_add_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(thumb_expand_imm_rot_arith(imm12));
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADD.W imm (rot) Rd != Rn + ROR(value)"))
    }
}

fn prop_sub_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(thumb_expand_imm_rot_arith(imm12));
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUB.W imm (rot) Rd != Rn - ROR(value)"))
    }
}

fn prop_arith_imm_w_rot_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    if rd == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BIC/ADD/SUB.W imm (rot) must not modify Rn (Rd != Rn)",
        ))
    }
}

const BIC_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & !ROR(0x80|imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_bic_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rot_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ADD_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + ROR(0x80|imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_add_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rot_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUB_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - ROR(0x80|imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_sub_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rot_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const BIC_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "BIC.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F020,
        width: 4,
        operand_fields: ARITH_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_IMM_W_ROT_OPERANDS,
    setup: setup_arith_imm_w_rot,
    execute: execute_thumb16,
    properties: BIC_IMM_W_ROT_PROPERTIES,
};

pub const ADD_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD.W Rd, Rn, #imm12 (Thumb-32, T3 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F100,
        width: 4,
        operand_fields: ARITH_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_IMM_W_ROT_OPERANDS,
    setup: setup_arith_imm_w_rot,
    execute: execute_thumb16,
    properties: ADD_IMM_W_ROT_PROPERTIES,
};

pub const SUB_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB.W Rd, Rn, #imm12 (Thumb-32, T3 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F1A0,
        width: 4,
        operand_fields: ARITH_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_IMM_W_ROT_OPERANDS,
    setup: setup_arith_imm_w_rot,
    execute: execute_thumb16,
    properties: SUB_IMM_W_ROT_PROPERTIES,
};

// ===== ADC/SBC/RSB.W (carry-aware / reversed) =====

const ADC_SBC_RSB_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_adc_sbc_rsb_imm_w_rot(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[3] as u32;
    state.reg.apsr.c = ops[4] != 0;
}

fn prop_adc_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let value = thumb_expand_imm_rot_arith(imm12);
    let (expected, _, _) = add_with_carry_u32(pre.reg.r[rn], value, pre.reg.apsr.c);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W imm (rot) Rd != AddWithCarry(Rn, ROR(value), pre.C)",
        ))
    }
}

fn prop_sbc_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let value = thumb_expand_imm_rot_arith(imm12);
    let (expected, _, _) = add_with_carry_u32(pre.reg.r[rn], !value, pre.reg.apsr.c);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBC.W imm (rot) Rd != AddWithCarry(Rn, !ROR(value), pre.C)",
        ))
    }
}

fn prop_rsb_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let value = thumb_expand_imm_rot_arith(imm12);
    let expected = value.wrapping_sub(pre.reg.r[rn]);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("RSB.W imm (rot) Rd != ROR(value) - Rn"))
    }
}

fn prop_adc_sbc_rsb_imm_w_rot_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    if rd == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC/SBC/RSB.W imm (rot) must not modify Rn (Rd != Rn)",
        ))
    }
}

const ADC_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, ROR(value), pre.C)",
        check: PropertyCheck::Custom(prop_adc_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_rsb_imm_w_rot_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SBC_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, !ROR(value), pre.C)",
        check: PropertyCheck::Custom(prop_sbc_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_rsb_imm_w_rot_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const RSB_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == ROR(value) - Rn (wrapping)",
        check: PropertyCheck::Custom(prop_rsb_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_adc_sbc_rsb_imm_w_rot_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADC_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADC.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F140,
        width: 4,
        operand_fields: ARITH_IMM_W_ROT_FIELDS,
    },
    operands: ADC_SBC_RSB_IMM_W_ROT_OPERANDS,
    setup: setup_adc_sbc_rsb_imm_w_rot,
    execute: execute_thumb16,
    properties: ADC_IMM_W_ROT_PROPERTIES,
};

pub const SBC_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBC.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F160,
        width: 4,
        operand_fields: ARITH_IMM_W_ROT_FIELDS,
    },
    operands: ADC_SBC_RSB_IMM_W_ROT_OPERANDS,
    setup: setup_adc_sbc_rsb_imm_w_rot,
    execute: execute_thumb16,
    properties: SBC_IMM_W_ROT_PROPERTIES,
};

pub const RSB_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSB.W Rd, Rn, #imm12 (Thumb-32, T2 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F1C0,
        width: 4,
        operand_fields: ARITH_IMM_W_ROT_FIELDS,
    },
    operands: ADC_SBC_RSB_IMM_W_ROT_OPERANDS,
    setup: setup_adc_sbc_rsb_imm_w_rot,
    execute: execute_thumb16,
    properties: RSB_IMM_W_ROT_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 129 — TST/TEQ/CMN/CMP.W imm12 rotation case (4 specs)
// ---------------------------------------------------------------------------
//
// Rotation-branch (imm12[11:10] != 00) companions to Step 121's
// flag-only modified-immediate compares with Rd=15 and S=1 baked in.
//
//   value = ROR(0x80 | imm12[6:0], imm12[11:7])
//
// op4 → mnemonic:
//   0000 → TST.W   (NZ from Rn & value; C = value[31] from ThumbExpandImm)
//   0100 → TEQ.W   (NZ from Rn ^ value; C = value[31] from ThumbExpandImm)
//   1000 → CMN.W   (NZCV from AddWithCarry(Rn, value, false))
//   1101 → CMP.W   (NZCV from AddWithCarry(Rn, !value, true))
//
// Bases (u32, S=1, Rd=15 baked in hw2[11:8] = 1111):
//   TST.W: 0x0F00_F010
//   TEQ.W: 0x0F00_F090
//   CMN.W: 0x0F00_F110
//   CMP.W: 0x0F00_F1B0
//
// Differences from the byte-replication forms (Step 121):
//   - imm12 domain is 0x400..=0xFFF (rotation branch)
//   - For TST/TEQ, C is no longer preserved: ThumbExpandImm in the
//     rotation branch sets carry_out = result[31], which the S=1 flag
//     update routes into APSR.C.
//   - V is still unchanged for TST/TEQ.

#[inline]
fn thumb_expand_imm_rot_compare(imm12: u32) -> u32 {
    let unrotated = 0x80 | (imm12 & 0x7F);
    let shift_n = (imm12 >> 7) & 0x1F;
    unrotated.rotate_right(shift_n)
}

const COMPARE_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const COMPARE_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_compare_imm_w_rot(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[2] as u32;
    state.reg.apsr.c = ops[3] != 0;
}

fn prop_tst_imm_w_rot_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let value = thumb_expand_imm_rot_compare(ops[1] as u32);
    let result = pre.reg.r[rn] & value;
    if post.reg.apsr.n == ((result >> 31) != 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TST.W imm (rot) N != bit31(Rn & value)"))
    }
}

fn prop_tst_imm_w_rot_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let value = thumb_expand_imm_rot_compare(ops[1] as u32);
    let result = pre.reg.r[rn] & value;
    if post.reg.apsr.z == (result == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TST.W imm (rot) Z != (Rn & value == 0)"))
    }
}

fn prop_teq_imm_w_rot_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let value = thumb_expand_imm_rot_compare(ops[1] as u32);
    let result = pre.reg.r[rn] ^ value;
    if post.reg.apsr.n == ((result >> 31) != 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TEQ.W imm (rot) N != bit31(Rn ^ value)"))
    }
}

fn prop_teq_imm_w_rot_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let value = thumb_expand_imm_rot_compare(ops[1] as u32);
    let result = pre.reg.r[rn] ^ value;
    if post.reg.apsr.z == (result == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("TEQ.W imm (rot) Z != (Rn ^ value == 0)"))
    }
}

fn prop_tst_teq_imm_w_rot_c(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let value = thumb_expand_imm_rot_compare(ops[1] as u32);
    let expected = (value >> 31) != 0;
    if post.reg.apsr.c == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "TST/TEQ.W imm (rot) C != ThumbExpandImm carry_out (= value[31])",
        ))
    }
}

fn prop_cmn_imm_w_rot_nzcv(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let value = thumb_expand_imm_rot_compare(ops[1] as u32);
    let (r, c, v) = add_with_carry_u32(pre.reg.r[rn], value, false);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMN.W imm (rot) NZCV != AddWithCarry(Rn, value, false)",
        ));
    }
    Ok(())
}

fn prop_cmp_imm_w_rot_nzcv(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let value = thumb_expand_imm_rot_compare(ops[1] as u32);
    let (r, c, v) = add_with_carry_u32(pre.reg.r[rn], !value, true);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMP.W imm (rot) NZCV != AddWithCarry(Rn, !value, true)",
        ));
    }
    Ok(())
}

const TST_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn & ROR(value))",
        check: PropertyCheck::Custom(prop_tst_imm_w_rot_n),
    },
    Property {
        name: "Z == (Rn & ROR(value) == 0)",
        check: PropertyCheck::Custom(prop_tst_imm_w_rot_z),
    },
    Property {
        name: "C == ROR(value)[31]",
        check: PropertyCheck::Custom(prop_tst_teq_imm_w_rot_c),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const TEQ_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn ^ ROR(value))",
        check: PropertyCheck::Custom(prop_teq_imm_w_rot_n),
    },
    Property {
        name: "Z == (Rn ^ ROR(value) == 0)",
        check: PropertyCheck::Custom(prop_teq_imm_w_rot_z),
    },
    Property {
        name: "C == ROR(value)[31]",
        check: PropertyCheck::Custom(prop_tst_teq_imm_w_rot_c),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const CMN_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZCV == AddWithCarry(Rn, ROR(value), false)",
        check: PropertyCheck::Custom(prop_cmn_imm_w_rot_nzcv),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const CMP_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZCV == AddWithCarry(Rn, !ROR(value), true)",
        check: PropertyCheck::Custom(prop_cmp_imm_w_rot_nzcv),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const TST_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST.W Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0F00_F010,
        width: 4,
        operand_fields: COMPARE_IMM_W_ROT_FIELDS,
    },
    operands: COMPARE_IMM_W_ROT_OPERANDS,
    setup: setup_compare_imm_w_rot,
    execute: execute_thumb16,
    properties: TST_IMM_W_ROT_PROPERTIES,
};

pub const TEQ_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "TEQ.W Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0F00_F090,
        width: 4,
        operand_fields: COMPARE_IMM_W_ROT_FIELDS,
    },
    operands: COMPARE_IMM_W_ROT_OPERANDS,
    setup: setup_compare_imm_w_rot,
    execute: execute_thumb16,
    properties: TEQ_IMM_W_ROT_PROPERTIES,
};

pub const CMN_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN.W Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0F00_F110,
        width: 4,
        operand_fields: COMPARE_IMM_W_ROT_FIELDS,
    },
    operands: COMPARE_IMM_W_ROT_OPERANDS,
    setup: setup_compare_imm_w_rot,
    execute: execute_thumb16,
    properties: CMN_IMM_W_ROT_PROPERTIES,
};

pub const CMP_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP.W Rn, #imm12 (Thumb-32, T2 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0F00_F1B0,
        width: 4,
        operand_fields: COMPARE_IMM_W_ROT_FIELDS,
    },
    operands: COMPARE_IMM_W_ROT_OPERANDS,
    setup: setup_compare_imm_w_rot,
    execute: execute_thumb16,
    properties: CMP_IMM_W_ROT_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 130 — MOVS/MVNS/ANDS/ORRS/EORS/BICS.W imm12 S=1 byte-rep (6 specs)
// ---------------------------------------------------------------------------
//
// Flag-updating (S=1) logic family modified-immediate. Same byte-
// replication imm12 domain as Step 116-119 (imm12 in 0..=0x3FF), but
// hw1 bit 4 = 1 routes the result through APSR flag updates.
//
// op4 → mnemonic (S=1):
//   0010 → MOVS.W   Rn=15 baked, base 0x0000_F05F
//   0011 → MVNS.W   Rn=15 baked, base 0x0000_F07F
//   0000 → ANDS.W   Rd != 15 (Rd=15 → TST); base 0x0000_F010
//   0010 → ORRS.W   Rn != 15 (Rn=15 → MOVS); base 0x0000_F050
//   0100 → EORS.W   Rd != 15 (Rd=15 → TEQ); base 0x0000_F090
//   0001 → BICS.W   base 0x0000_F030
//
// Operand framework forces Rd in 0..=12 (Register {max:12}), so
// ANDS/EORS never dispatch to TST/TEQ. Likewise ORRS' Rn is variable
// 0..=12 so it never dispatches to MOVS.
//
// Flag updates (top2=00 byte-rep branch):
//   N = bit31(result)
//   Z = (result == 0)
//   C unchanged (ThumbExpandImm carry_out = carry_in = pre.C)
//   V unchanged
//
// imm12 in 0..=0x3FF gives 4 byte-replication sub-cases; thumb_expand_imm
// helper reused locally.

#[inline]
fn thumb_expand_imm_byterep(imm12: u32) -> u32 {
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

// ===== MOVS.W / MVNS.W (Rn=15 baked) =====

const MOV_MVN_S_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const MOV_MVN_S_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_mov_mvn_s_imm_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.apsr.c = ops[2] != 0;
}

fn prop_movs_imm_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let imm12 = ops[1] as u32;
    if post.reg.r[rd] == thumb_expand_imm_byterep(imm12) {
        Ok(())
    } else {
        Err(PropFailure::new("MOVS.W imm Rd != ThumbExpandImm(imm12)"))
    }
}

fn prop_mvns_imm_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let imm12 = ops[1] as u32;
    if post.reg.r[rd] == !thumb_expand_imm_byterep(imm12) {
        Ok(())
    } else {
        Err(PropFailure::new("MVNS.W imm Rd != !ThumbExpandImm(imm12)"))
    }
}

fn prop_movs_imm_w_n(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let imm12 = ops[1] as u32;
    let result = thumb_expand_imm_byterep(imm12);
    if post.reg.apsr.n == ((result >> 31) != 0) {
        Ok(())
    } else {
        Err(PropFailure::new("MOVS.W imm N != bit31(result)"))
    }
}

fn prop_movs_imm_w_z(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let imm12 = ops[1] as u32;
    let result = thumb_expand_imm_byterep(imm12);
    if post.reg.apsr.z == (result == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("MOVS.W imm Z != (result == 0)"))
    }
}

fn prop_mvns_imm_w_n(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let imm12 = ops[1] as u32;
    let result = !thumb_expand_imm_byterep(imm12);
    if post.reg.apsr.n == ((result >> 31) != 0) {
        Ok(())
    } else {
        Err(PropFailure::new("MVNS.W imm N != bit31(!result)"))
    }
}

fn prop_mvns_imm_w_z(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let imm12 = ops[1] as u32;
    let result = !thumb_expand_imm_byterep(imm12);
    if post.reg.apsr.z == (result == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("MVNS.W imm Z != (!result == 0)"))
    }
}

const MOVS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_movs_imm_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_movs_imm_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_movs_imm_w_z),
    },
    Property {
        name: "C unchanged (top2=00 ThumbExpandImm preserves C)",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const MVNS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == !ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_mvns_imm_w_result),
    },
    Property {
        name: "N == bit31(!result)",
        check: PropertyCheck::Custom(prop_mvns_imm_w_n),
    },
    Property {
        name: "Z == (!result == 0)",
        check: PropertyCheck::Custom(prop_mvns_imm_w_z),
    },
    Property {
        name: "C unchanged (top2=00 ThumbExpandImm preserves C)",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MOVS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOVS.W Rd, #imm12 (Thumb-32, T2 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F05F,
        width: 4,
        operand_fields: MOV_MVN_S_IMM_W_FIELDS,
    },
    operands: MOV_MVN_S_IMM_W_OPERANDS,
    setup: setup_mov_mvn_s_imm_w,
    execute: execute_thumb16,
    properties: MOVS_IMM_W_PROPERTIES,
};

pub const MVNS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVNS.W Rd, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F07F,
        width: 4,
        operand_fields: MOV_MVN_S_IMM_W_FIELDS,
    },
    operands: MOV_MVN_S_IMM_W_OPERANDS,
    setup: setup_mov_mvn_s_imm_w,
    execute: execute_thumb16,
    properties: MVNS_IMM_W_PROPERTIES,
};

// ===== ANDS/ORRS/EORS/BICS.W (Rn variable) =====

const LOGIC_S_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const LOGIC_S_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_logic_s_imm_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[3] as u32;
    state.reg.apsr.c = ops[4] != 0;
}

#[inline]
fn logic_s_imm_w_compute(op_kind: u8, rn_val: u32, value: u32) -> u32 {
    match op_kind {
        0 => rn_val & value,  // AND
        1 => rn_val | value,  // ORR
        2 => rn_val ^ value,  // EOR
        3 => rn_val & !value, // BIC
        4 => rn_val | !value, // ORN
        _ => 0,
    }
}

fn prop_ands_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let value = thumb_expand_imm_byterep(ops[2] as u32);
    let expected = logic_s_imm_w_compute(0, pre.reg.r[rn], value);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ANDS.W imm Rd != Rn & ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_orrs_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let value = thumb_expand_imm_byterep(ops[2] as u32);
    let expected = logic_s_imm_w_compute(1, pre.reg.r[rn], value);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORRS.W imm Rd != Rn | ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_eors_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let value = thumb_expand_imm_byterep(ops[2] as u32);
    let expected = logic_s_imm_w_compute(2, pre.reg.r[rn], value);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "EORS.W imm Rd != Rn ^ ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_bics_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let value = thumb_expand_imm_byterep(ops[2] as u32);
    let expected = logic_s_imm_w_compute(3, pre.reg.r[rn], value);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BICS.W imm Rd != Rn & !ThumbExpandImm(imm12)",
        ))
    }
}

fn prop_logic_s_imm_w_n(
    op_kind: u8,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let value = thumb_expand_imm_byterep(ops[2] as u32);
    let result = logic_s_imm_w_compute(op_kind, pre.reg.r[rn], value);
    if post.reg.apsr.n == ((result >> 31) != 0) {
        Ok(())
    } else {
        Err(PropFailure::new("logic S-form imm N != bit31(result)"))
    }
}

fn prop_logic_s_imm_w_z(
    op_kind: u8,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let value = thumb_expand_imm_byterep(ops[2] as u32);
    let result = logic_s_imm_w_compute(op_kind, pre.reg.r[rn], value);
    if post.reg.apsr.z == (result == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("logic S-form imm Z != (result == 0)"))
    }
}

fn prop_ands_imm_w_n(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_n(0, p, q, o)
}
fn prop_ands_imm_w_z(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_z(0, p, q, o)
}
fn prop_orrs_imm_w_n(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_n(1, p, q, o)
}
fn prop_orrs_imm_w_z(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_z(1, p, q, o)
}
fn prop_eors_imm_w_n(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_n(2, p, q, o)
}
fn prop_eors_imm_w_z(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_z(2, p, q, o)
}
fn prop_bics_imm_w_n(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_n(3, p, q, o)
}
fn prop_bics_imm_w_z(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_z(3, p, q, o)
}

fn prop_logic_s_imm_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    if rd == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "logic S-form imm must not modify Rn (Rd != Rn)",
        ))
    }
}

const ANDS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_ands_imm_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_ands_imm_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_ands_imm_w_z),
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
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORRS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_orrs_imm_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_orrs_imm_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_orrs_imm_w_z),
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
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EORS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn ^ ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_eors_imm_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_eors_imm_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_eors_imm_w_z),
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
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const BICS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & !ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_bics_imm_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_bics_imm_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_bics_imm_w_z),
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
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ANDS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ANDS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F010,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_FIELDS,
    },
    operands: LOGIC_S_IMM_W_OPERANDS,
    setup: setup_logic_s_imm_w,
    execute: execute_thumb16,
    properties: ANDS_IMM_W_PROPERTIES,
};

pub const ORRS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORRS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F050,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_FIELDS,
    },
    operands: LOGIC_S_IMM_W_OPERANDS,
    setup: setup_logic_s_imm_w,
    execute: execute_thumb16,
    properties: ORRS_IMM_W_PROPERTIES,
};

pub const EORS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "EORS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F090,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_FIELDS,
    },
    operands: LOGIC_S_IMM_W_OPERANDS,
    setup: setup_logic_s_imm_w,
    execute: execute_thumb16,
    properties: EORS_IMM_W_PROPERTIES,
};

pub const BICS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "BICS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F030,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_FIELDS,
    },
    operands: LOGIC_S_IMM_W_OPERANDS,
    setup: setup_logic_s_imm_w,
    execute: execute_thumb16,
    properties: BICS_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 131 — ADDS/SUBS/ADCS/SBCS/RSBS.W imm12 S=1 byte-rep (5 specs)
// ---------------------------------------------------------------------------
//
// S=1 (flag-updating) arithmetic / carry-aware modified-immediate
// family with byte-replication imm12 domain (0..=0x3FF). Same encoding
// shape as the S=0 forms (Steps 119-120) plus hw1 bit 4 = 1.
//
// Bases (S=1):
//   ADDS.W: 0x0000_F110  (Rd = AddWithCarry(Rn, imm, false); CMN when Rd=15)
//   SUBS.W: 0x0000_F1B0  (Rd = AddWithCarry(Rn, !imm, true); CMP when Rd=15)
//   ADCS.W: 0x0000_F150  (Rd = AddWithCarry(Rn, imm, pre.C))
//   SBCS.W: 0x0000_F170  (Rd = AddWithCarry(Rn, !imm, pre.C))
//   RSBS.W: 0x0000_F1D0  (Rd = AddWithCarry(!Rn, imm, true))
//
// Operand framework forces Rd in 0..=12, so ADDS/SUBS never dispatch to
// CMN/CMP.
//
// Flag updates: NZCV all derived from AddWithCarry's full result.

const ARITH_S_IMM_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const ARITH_S_IMM_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate { min: 0, max: 0x3FF },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_arith_s_imm_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[3] as u32;
    state.reg.apsr.c = ops[4] != 0;
}

#[inline]
fn arith_s_imm_w_byterep(imm12: u32) -> u32 {
    let pattern = (imm12 >> 8) & 0x03;
    let byte = imm12 & 0xFF;
    match pattern {
        0b00 => byte,
        0b01 => (byte << 16) | byte,
        0b10 => (byte << 24) | (byte << 8),
        _ => (byte << 24) | (byte << 16) | (byte << 8) | byte,
    }
}

#[inline]
fn arith_s_imm_w_compute(op_kind: u8, rn_val: u32, value: u32, cin: bool) -> (u32, bool, bool) {
    match op_kind {
        0 => add_with_carry_u32(rn_val, value, false), // ADDS
        1 => add_with_carry_u32(rn_val, !value, true), // SUBS
        2 => add_with_carry_u32(rn_val, value, cin),   // ADCS
        3 => add_with_carry_u32(rn_val, !value, cin),  // SBCS
        4 => add_with_carry_u32(!rn_val, value, true), // RSBS
        _ => (0, false, false),
    }
}

fn prop_arith_s_imm_w_full(
    op_kind: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let value = arith_s_imm_w_byterep(ops[2] as u32);
    let (r, c, v) = arith_s_imm_w_compute(op_kind, pre.reg.r[rn], value, pre.reg.apsr.c);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.r[rd] != r
        || post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

fn prop_adds_imm_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_full(
        0,
        "ADDS.W imm Rd/NZCV != AddWithCarry(Rn, value, false)",
        p,
        q,
        o,
    )
}
fn prop_subs_imm_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_full(
        1,
        "SUBS.W imm Rd/NZCV != AddWithCarry(Rn, !value, true)",
        p,
        q,
        o,
    )
}
fn prop_adcs_imm_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_full(
        2,
        "ADCS.W imm Rd/NZCV != AddWithCarry(Rn, value, pre.C)",
        p,
        q,
        o,
    )
}
fn prop_sbcs_imm_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_full(
        3,
        "SBCS.W imm Rd/NZCV != AddWithCarry(Rn, !value, pre.C)",
        p,
        q,
        o,
    )
}
fn prop_rsbs_imm_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_full(
        4,
        "RSBS.W imm Rd/NZCV != AddWithCarry(!Rn, value, true)",
        p,
        q,
        o,
    )
}

fn prop_arith_s_imm_w_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    if rd == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "arith S-form imm must not modify Rn (Rd != Rn)",
        ))
    }
}

const ADDS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, ThumbExpandImm(imm12), false)",
        check: PropertyCheck::Custom(prop_adds_imm_w),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUBS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, !ThumbExpandImm(imm12), true)",
        check: PropertyCheck::Custom(prop_subs_imm_w),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ADCS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, value, pre.C)",
        check: PropertyCheck::Custom(prop_adcs_imm_w),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SBCS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, !value, pre.C)",
        check: PropertyCheck::Custom(prop_sbcs_imm_w),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const RSBS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(!Rn, value, true)",
        check: PropertyCheck::Custom(prop_rsbs_imm_w),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADDS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS.W Rd, Rn, #imm12 (Thumb-32, T3 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F110,
        width: 4,
        operand_fields: ARITH_S_IMM_W_FIELDS,
    },
    operands: ARITH_S_IMM_W_OPERANDS,
    setup: setup_arith_s_imm_w,
    execute: execute_thumb16,
    properties: ADDS_IMM_W_PROPERTIES,
};

pub const SUBS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS.W Rd, Rn, #imm12 (Thumb-32, T3 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F1B0,
        width: 4,
        operand_fields: ARITH_S_IMM_W_FIELDS,
    },
    operands: ARITH_S_IMM_W_OPERANDS,
    setup: setup_arith_s_imm_w,
    execute: execute_thumb16,
    properties: SUBS_IMM_W_PROPERTIES,
};

pub const ADCS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADCS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F150,
        width: 4,
        operand_fields: ARITH_S_IMM_W_FIELDS,
    },
    operands: ARITH_S_IMM_W_OPERANDS,
    setup: setup_arith_s_imm_w,
    execute: execute_thumb16,
    properties: ADCS_IMM_W_PROPERTIES,
};

pub const SBCS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBCS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F170,
        width: 4,
        operand_fields: ARITH_S_IMM_W_FIELDS,
    },
    operands: ARITH_S_IMM_W_OPERANDS,
    setup: setup_arith_s_imm_w,
    execute: execute_thumb16,
    properties: SBCS_IMM_W_PROPERTIES,
};

pub const RSBS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSBS.W Rd, Rn, #imm12 (Thumb-32, T2 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F1D0,
        width: 4,
        operand_fields: ARITH_S_IMM_W_FIELDS,
    },
    operands: ARITH_S_IMM_W_OPERANDS,
    setup: setup_arith_s_imm_w,
    execute: execute_thumb16,
    properties: RSBS_IMM_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 132 — MOVS/MVNS/ANDS/ORRS/EORS/BICS.W imm12 S=1 rotation (6 specs)
// ---------------------------------------------------------------------------
//
// Rotation-branch (imm12 in 0x400..=0xFFF) companions to Step 130's
// S=1 byte-rep specs. Same encoding bases; only the imm12 domain and
// expected C-flag computation differ.
//
//   value = ROR(0x80 | imm12[6:0], imm12[11:7])
//
// Specs (S=1 rotation):
//   MOVS.W:  base 0x0000_F05F, Rd = ROR(value)
//   MVNS.W:  base 0x0000_F07F, Rd = !ROR(value)
//   ANDS.W:  base 0x0000_F010, Rd = Rn & ROR(value)
//   ORRS.W:  base 0x0000_F050, Rd = Rn | ROR(value)
//   EORS.W:  base 0x0000_F090, Rd = Rn ^ ROR(value)
//   BICS.W:  base 0x0000_F030, Rd = Rn & !ROR(value)
//
// Flag updates:
//   N = bit31(result), Z = (result == 0)
//   C = ROR(value)[31] (ThumbExpandImm carry_out — NOT preserved)
//   V unchanged

#[inline]
fn thumb_expand_imm_rot_s_logic(imm12: u32) -> u32 {
    let unrotated = 0x80 | (imm12 & 0x7F);
    let shift_n = (imm12 >> 7) & 0x1F;
    unrotated.rotate_right(shift_n)
}

// ===== MOVS.W / MVNS.W rotation (Rn=15 baked) =====

const MOV_MVN_S_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const MOV_MVN_S_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
];

fn setup_mov_mvn_s_imm_w_rot(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_movs_imm_w_rot_full(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let value = thumb_expand_imm_rot_s_logic(ops[1] as u32);
    let exp_c = (value >> 31) != 0;
    if post.reg.r[rd] != value
        || post.reg.apsr.n != ((value >> 31) != 0)
        || post.reg.apsr.z != (value == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(
            "MOVS.W imm (rot) Rd/NZC != ROR(value) / bit31 / ==0 / value[31]",
        ));
    }
    Ok(())
}

fn prop_mvns_imm_w_rot_full(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let value = thumb_expand_imm_rot_s_logic(ops[1] as u32);
    let result = !value;
    let exp_c = (value >> 31) != 0;
    if post.reg.r[rd] != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(
            "MVNS.W imm (rot) Rd/NZC != !ROR(value) / bit31 / ==0 / value[31]",
        ));
    }
    Ok(())
}

const MOVS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZC == (value, bit31, ==0, value[31])",
        check: PropertyCheck::Custom(prop_movs_imm_w_rot_full),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const MVNS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZC == (!value, bit31, ==0, value[31])",
        check: PropertyCheck::Custom(prop_mvns_imm_w_rot_full),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MOVS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOVS.W Rd, #imm12 (Thumb-32, T2 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F05F,
        width: 4,
        operand_fields: MOV_MVN_S_IMM_W_ROT_FIELDS,
    },
    operands: MOV_MVN_S_IMM_W_ROT_OPERANDS,
    setup: setup_mov_mvn_s_imm_w_rot,
    execute: execute_thumb16,
    properties: MOVS_IMM_W_ROT_PROPERTIES,
};

pub const MVNS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVNS.W Rd, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F07F,
        width: 4,
        operand_fields: MOV_MVN_S_IMM_W_ROT_FIELDS,
    },
    operands: MOV_MVN_S_IMM_W_ROT_OPERANDS,
    setup: setup_mov_mvn_s_imm_w_rot,
    execute: execute_thumb16,
    properties: MVNS_IMM_W_ROT_PROPERTIES,
};

// ===== ANDS/ORRS/EORS/BICS.W rotation (Rn variable) =====

const LOGIC_S_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const LOGIC_S_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_logic_s_imm_w_rot(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[3] as u32;
}

#[inline]
fn logic_s_imm_w_rot_compute(op_kind: u8, rn_val: u32, value: u32) -> u32 {
    match op_kind {
        0 => rn_val & value,
        1 => rn_val | value,
        2 => rn_val ^ value,
        3 => rn_val & !value,
        4 => rn_val | !value,
        _ => 0,
    }
}

fn prop_logic_s_imm_w_rot_full(
    op_kind: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let value = thumb_expand_imm_rot_s_logic(ops[2] as u32);
    let result = logic_s_imm_w_rot_compute(op_kind, pre.reg.r[rn], value);
    let exp_c = (value >> 31) != 0;
    if post.reg.r[rd] != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

fn prop_ands_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_rot_full(
        0,
        "ANDS.W imm (rot) Rd/NZC != Rn & ROR(value) / NZ(result) / value[31]",
        p,
        q,
        o,
    )
}
fn prop_orrs_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_rot_full(
        1,
        "ORRS.W imm (rot) Rd/NZC != Rn | ROR(value) / NZ(result) / value[31]",
        p,
        q,
        o,
    )
}
fn prop_eors_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_rot_full(
        2,
        "EORS.W imm (rot) Rd/NZC != Rn ^ ROR(value) / NZ(result) / value[31]",
        p,
        q,
        o,
    )
}
fn prop_bics_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_rot_full(
        3,
        "BICS.W imm (rot) Rd/NZC != Rn & !ROR(value) / NZ(result) / value[31]",
        p,
        q,
        o,
    )
}

fn prop_logic_s_imm_w_rot_rn_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    if rd == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "logic S-form imm (rot) must not modify Rn (Rd != Rn)",
        ))
    }
}

const ANDS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn & ROR(value), bit31, ==0, value[31])",
        check: PropertyCheck::Custom(prop_ands_imm_w_rot),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORRS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn | ROR(value), bit31, ==0, value[31])",
        check: PropertyCheck::Custom(prop_orrs_imm_w_rot),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EORS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn ^ ROR(value), bit31, ==0, value[31])",
        check: PropertyCheck::Custom(prop_eors_imm_w_rot),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const BICS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn & !ROR(value), bit31, ==0, value[31])",
        check: PropertyCheck::Custom(prop_bics_imm_w_rot),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ANDS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ANDS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F010,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_S_IMM_W_ROT_OPERANDS,
    setup: setup_logic_s_imm_w_rot,
    execute: execute_thumb16,
    properties: ANDS_IMM_W_ROT_PROPERTIES,
};

pub const ORRS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORRS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F050,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_S_IMM_W_ROT_OPERANDS,
    setup: setup_logic_s_imm_w_rot,
    execute: execute_thumb16,
    properties: ORRS_IMM_W_ROT_PROPERTIES,
};

pub const EORS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "EORS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F090,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_S_IMM_W_ROT_OPERANDS,
    setup: setup_logic_s_imm_w_rot,
    execute: execute_thumb16,
    properties: EORS_IMM_W_ROT_PROPERTIES,
};

pub const BICS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "BICS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F030,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_S_IMM_W_ROT_OPERANDS,
    setup: setup_logic_s_imm_w_rot,
    execute: execute_thumb16,
    properties: BICS_IMM_W_ROT_PROPERTIES,
};

// ===========================================================================
// ORN.W / ORNS.W #imm12 (Thumb-32 T1 modified-immediate, op4=0011, Rn != 15).
// ORN = OR NOT: Rd = Rn | !ThumbExpandImm(imm12). The only modified-immediate
// logic op whose specs were never authored (siblings AND/ORR/EOR/BIC exist);
// mirrors BIC (AND NOT). Closes the Imm:Orn structural gap. Semantics are
// proptest-verified in isa_spec_runner.rs. base F060 (S=0) / F070 (S=1).
// ===========================================================================

// --- byte-rep, non-S (base 0xF060), mirrors BIC_IMM_W ---
fn prop_orn_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.r[rn] | !thumb_expand_imm_simple_arith(imm12);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORN.W imm Rd != Rn | !ThumbExpandImm(imm12)",
        ))
    }
}

const ORN_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | !ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_orn_imm_w_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ORN_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORN.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate)",
    encoding: Encoding {
        base: 0x0000_F060,
        width: 4,
        operand_fields: ARITH_IMM_W_FIELDS,
    },
    operands: ARITH_IMM_W_OPERANDS,
    setup: setup_arith_imm_w,
    execute: execute_thumb16,
    properties: ORN_IMM_W_PROPERTIES,
};

// --- byte-rep, S=1 (base 0xF070), mirrors BICS_IMM_W ---
fn prop_orns_imm_w_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let value = thumb_expand_imm_byterep(ops[2] as u32);
    let expected = logic_s_imm_w_compute(4, pre.reg.r[rn], value);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORNS.W imm Rd != Rn | !ThumbExpandImm(imm12)",
        ))
    }
}
fn prop_orns_imm_w_n(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_n(4, p, q, o)
}
fn prop_orns_imm_w_z(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_z(4, p, q, o)
}

const ORNS_IMM_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | !ThumbExpandImm(imm12)",
        check: PropertyCheck::Custom(prop_orns_imm_w_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_orns_imm_w_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_orns_imm_w_z),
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
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rn_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ORNS_IMM_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORNS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-immediate, S=1)",
    encoding: Encoding {
        base: 0x0000_F070,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_FIELDS,
    },
    operands: LOGIC_S_IMM_W_OPERANDS,
    setup: setup_logic_s_imm_w,
    execute: execute_thumb16,
    properties: ORNS_IMM_W_PROPERTIES,
};

// --- rotation, non-S (base 0xF060), mirrors BIC_IMM_W_ROT ---
fn prop_orn_imm_w_rot_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm12 = ops[2] as u32;
    let expected = pre.reg.r[rn] | !thumb_expand_imm_rot_arith(imm12);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORN.W imm (rot) Rd != Rn | !ROR(0x80|imm12[6:0], imm12[11:7])",
        ))
    }
}

const ORN_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | !ROR(0x80|imm12[6:0], imm12[11:7])",
        check: PropertyCheck::Custom(prop_orn_imm_w_rot_result),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_imm_w_rot_rn_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ORN_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORN.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation case)",
    encoding: Encoding {
        base: 0x0000_F060,
        width: 4,
        operand_fields: ARITH_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_IMM_W_ROT_OPERANDS,
    setup: setup_arith_imm_w_rot,
    execute: execute_thumb16,
    properties: ORN_IMM_W_ROT_PROPERTIES,
};

// --- rotation, S=1 (base 0xF070), mirrors BICS_IMM_W_ROT ---
fn prop_orns_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_s_imm_w_rot_full(
        4,
        "ORNS.W imm (rot) Rd/NZC != Rn | !ROR(value) / NZ(result) / value[31]",
        p,
        q,
        o,
    )
}

const ORNS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn | !ROR(value), bit31, ==0, value[31])",
        check: PropertyCheck::Custom(prop_orns_imm_w_rot),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_logic_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ORNS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORNS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F070,
        width: 4,
        operand_fields: LOGIC_S_IMM_W_ROT_FIELDS,
    },
    operands: LOGIC_S_IMM_W_ROT_OPERANDS,
    setup: setup_logic_s_imm_w_rot,
    execute: execute_thumb16,
    properties: ORNS_IMM_W_ROT_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 133 — ADDS/SUBS/ADCS/SBCS/RSBS.W imm12 S=1 rotation (5 specs)
// ---------------------------------------------------------------------------
//
// Rotation-branch (imm12 in 0x400..=0xFFF) companions to Step 131's
// S=1 byte-rep arithmetic specs. Same encoding bases; only the imm12
// domain and value computation differ.
//
//   value = ROR(0x80 | imm12[6:0], imm12[11:7])
//
// Bases (S=1):
//   ADDS.W: 0x0000_F110
//   SUBS.W: 0x0000_F1B0
//   ADCS.W: 0x0000_F150
//   SBCS.W: 0x0000_F170
//   RSBS.W: 0x0000_F1D0
//
// Operations: NZCV all derived from AddWithCarry's full result, so the
// rotation branch's ThumbExpandImm carry_out is irrelevant for these
// (carry comes from the arithmetic result, not the immediate).

const ARITH_S_IMM_W_ROT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm12",
        bits: &[
            BitRange { lsb: 10, width: 1 },
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 16, width: 8 },
        ],
    },
];

const ARITH_S_IMM_W_ROT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "imm12",
        kind: OperandKind::Immediate {
            min: 0x400,
            max: 0xFFF,
        },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_arith_s_imm_w_rot(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    state.reg.r[rn] = ops[3] as u32;
    state.reg.apsr.c = ops[4] != 0;
}

#[inline]
fn arith_s_imm_w_rot_value(imm12: u32) -> u32 {
    let unrotated = 0x80 | (imm12 & 0x7F);
    let shift_n = (imm12 >> 7) & 0x1F;
    unrotated.rotate_right(shift_n)
}

#[inline]
fn arith_s_imm_w_rot_compute(op_kind: u8, rn_val: u32, value: u32, cin: bool) -> (u32, bool, bool) {
    match op_kind {
        0 => add_with_carry_u32(rn_val, value, false),
        1 => add_with_carry_u32(rn_val, !value, true),
        2 => add_with_carry_u32(rn_val, value, cin),
        3 => add_with_carry_u32(rn_val, !value, cin),
        4 => add_with_carry_u32(!rn_val, value, true),
        _ => (0, false, false),
    }
}

fn prop_arith_s_imm_w_rot_full(
    op_kind: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    let value = arith_s_imm_w_rot_value(ops[2] as u32);
    let (r, c, v) = arith_s_imm_w_rot_compute(op_kind, pre.reg.r[rn], value, pre.reg.apsr.c);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.r[rd] != r
        || post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

fn prop_adds_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_rot_full(
        0,
        "ADDS.W imm (rot) Rd/NZCV != AddWithCarry(Rn, ROR(value), false)",
        p,
        q,
        o,
    )
}
fn prop_subs_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_rot_full(
        1,
        "SUBS.W imm (rot) Rd/NZCV != AddWithCarry(Rn, !ROR(value), true)",
        p,
        q,
        o,
    )
}
fn prop_adcs_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_rot_full(
        2,
        "ADCS.W imm (rot) Rd/NZCV != AddWithCarry(Rn, ROR(value), pre.C)",
        p,
        q,
        o,
    )
}
fn prop_sbcs_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_rot_full(
        3,
        "SBCS.W imm (rot) Rd/NZCV != AddWithCarry(Rn, !ROR(value), pre.C)",
        p,
        q,
        o,
    )
}
fn prop_rsbs_imm_w_rot(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s_imm_w_rot_full(
        4,
        "RSBS.W imm (rot) Rd/NZCV != AddWithCarry(!Rn, ROR(value), true)",
        p,
        q,
        o,
    )
}

fn prop_arith_s_imm_w_rot_rn_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let rn = ops[1] as usize;
    if rd == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "arith S-form imm (rot) must not modify Rn (Rd != Rn)",
        ))
    }
}

const ADDS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, ROR(value), false)",
        check: PropertyCheck::Custom(prop_adds_imm_w_rot),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUBS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, !ROR(value), true)",
        check: PropertyCheck::Custom(prop_subs_imm_w_rot),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ADCS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, ROR(value), pre.C)",
        check: PropertyCheck::Custom(prop_adcs_imm_w_rot),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SBCS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, !ROR(value), pre.C)",
        check: PropertyCheck::Custom(prop_sbcs_imm_w_rot),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const RSBS_IMM_W_ROT_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(!Rn, ROR(value), true)",
        check: PropertyCheck::Custom(prop_rsbs_imm_w_rot),
    },
    Property {
        name: "Rn unchanged (unless Rd == Rn)",
        check: PropertyCheck::Custom(prop_arith_s_imm_w_rot_rn_unchanged),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADDS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS.W Rd, Rn, #imm12 (Thumb-32, T3 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F110,
        width: 4,
        operand_fields: ARITH_S_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_S_IMM_W_ROT_OPERANDS,
    setup: setup_arith_s_imm_w_rot,
    execute: execute_thumb16,
    properties: ADDS_IMM_W_ROT_PROPERTIES,
};

pub const SUBS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS.W Rd, Rn, #imm12 (Thumb-32, T3 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F1B0,
        width: 4,
        operand_fields: ARITH_S_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_S_IMM_W_ROT_OPERANDS,
    setup: setup_arith_s_imm_w_rot,
    execute: execute_thumb16,
    properties: SUBS_IMM_W_ROT_PROPERTIES,
};

pub const ADCS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADCS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F150,
        width: 4,
        operand_fields: ARITH_S_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_S_IMM_W_ROT_OPERANDS,
    setup: setup_arith_s_imm_w_rot,
    execute: execute_thumb16,
    properties: ADCS_IMM_W_ROT_PROPERTIES,
};

pub const SBCS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBCS.W Rd, Rn, #imm12 (Thumb-32, T1 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F170,
        width: 4,
        operand_fields: ARITH_S_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_S_IMM_W_ROT_OPERANDS,
    setup: setup_arith_s_imm_w_rot,
    execute: execute_thumb16,
    properties: SBCS_IMM_W_ROT_PROPERTIES,
};

pub const RSBS_IMM_W_ROT: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSBS.W Rd, Rn, #imm12 (Thumb-32, T2 modified-imm rotation, S=1)",
    encoding: Encoding {
        base: 0x0000_F1D0,
        width: 4,
        operand_fields: ARITH_S_IMM_W_ROT_FIELDS,
    },
    operands: ARITH_S_IMM_W_ROT_OPERANDS,
    setup: setup_arith_s_imm_w_rot,
    execute: execute_thumb16,
    properties: RSBS_IMM_W_ROT_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 134 — BICS/ADCS/SBCS/RSBS.W register form S=1 (4 specs)
// ---------------------------------------------------------------------------
//
// Flag-setting register-form siblings to BIC/ADC/SBC/RSB.W (Steps
// covered earlier). Same encoding shape as the existing S=0 forms,
// only the S bit (hw1[4]) differs.
//
// Bases (hw2 = 0:imm3=0:Rd:imm2=0:type=LSL:Rm, S=1):
//   BICS.W: 0x0000_EA30  (Rd = Rn & !Rm; updates NZ; C unchanged for type=LSL imm5=0)
//   ADCS.W: 0x0000_EB50  (Rd, NZCV from AddWithCarry(Rn, Rm, pre.C))
//   SBCS.W: 0x0000_EB70  (Rd, NZCV from AddWithCarry(Rn, !Rm, pre.C))
//   RSBS.W: 0x0000_EBD0  (Rd, NZCV from AddWithCarry(!Rn, Rm, true))
//
// For LSL #0 (no shift), the shifter carry_out equals carry_in (= pre.C),
// so the C flag is preserved for BICS.W. ADCS/SBCS/RSBS derive their
// C/V from the AddWithCarry result.

const REG_W_S1_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const REG_W_S1_OPERANDS_NO_C: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

const REG_W_S1_OPERANDS_WITH_C: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_reg_w_s1_no_c(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn setup_reg_w_s1_with_c(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
    state.reg.apsr.c = ops[5] != 0;
}

// ===== BICS.W register form (no C dep) =====

fn prop_bics_w_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) & !pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
    {
        return Err(PropFailure::new("BICS.W Rd/NZ != (Rn & !Rm) / bit31 / ==0"));
    }
    Ok(())
}

const BICS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZ == (Rn & !Rm, bit31, ==0)",
        check: PropertyCheck::Custom(prop_bics_w_full),
    },
    Property {
        name: "C unchanged (LSL #0 preserves C)",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const BICS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "BICS.W Rd, Rn, Rm (Thumb-32, register form, S=1)",
    encoding: Encoding {
        base: 0x0000_EA30,
        width: 4,
        operand_fields: REG_W_S1_FIELDS,
    },
    operands: REG_W_S1_OPERANDS_NO_C,
    setup: setup_reg_w_s1_no_c,
    execute: execute_thumb16,
    properties: BICS_W_PROPERTIES,
};

// ===== ADCS/SBCS/RSBS.W register form (NZCV from AddWithCarry) =====

#[inline]
fn reg_w_s1_arith_compute(op_kind: u8, rn_val: u32, rm_val: u32, cin: bool) -> (u32, bool, bool) {
    match op_kind {
        0 => add_with_carry_u32(rn_val, rm_val, cin),   // ADCS
        1 => add_with_carry_u32(rn_val, !rm_val, cin),  // SBCS
        2 => add_with_carry_u32(!rn_val, rm_val, true), // RSBS
        _ => (0, false, false),
    }
}

fn prop_reg_w_s1_arith_full(
    op_kind: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let (r, c, v) = reg_w_s1_arith_compute(
        op_kind,
        pre.reg.read_reg(rn),
        pre.reg.read_reg(rm),
        pre.reg.apsr.c,
    );
    if post.reg.read_reg(rd) != r
        || post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

fn prop_adcs_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_reg_w_s1_arith_full(0, "ADCS.W Rd/NZCV != AddWithCarry(Rn, Rm, pre.C)", p, q, o)
}
fn prop_sbcs_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_reg_w_s1_arith_full(1, "SBCS.W Rd/NZCV != AddWithCarry(Rn, !Rm, pre.C)", p, q, o)
}
fn prop_rsbs_w(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_reg_w_s1_arith_full(2, "RSBS.W Rd/NZCV != AddWithCarry(!Rn, Rm, true)", p, q, o)
}

const ADCS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, Rm, pre.C)",
        check: PropertyCheck::Custom(prop_adcs_w),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SBCS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(Rn, !Rm, pre.C)",
        check: PropertyCheck::Custom(prop_sbcs_w),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const RSBS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZCV == AddWithCarry(!Rn, Rm, true)",
        check: PropertyCheck::Custom(prop_rsbs_w),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADCS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADCS.W Rd, Rn, Rm (Thumb-32, register form, S=1)",
    encoding: Encoding {
        base: 0x0000_EB50,
        width: 4,
        operand_fields: REG_W_S1_FIELDS,
    },
    operands: REG_W_S1_OPERANDS_WITH_C,
    setup: setup_reg_w_s1_with_c,
    execute: execute_thumb16,
    properties: ADCS_W_PROPERTIES,
};

pub const SBCS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBCS.W Rd, Rn, Rm (Thumb-32, register form, S=1)",
    encoding: Encoding {
        base: 0x0000_EB70,
        width: 4,
        operand_fields: REG_W_S1_FIELDS,
    },
    operands: REG_W_S1_OPERANDS_WITH_C,
    setup: setup_reg_w_s1_with_c,
    execute: execute_thumb16,
    properties: SBCS_W_PROPERTIES,
};

pub const RSBS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSBS.W Rd, Rn, Rm (Thumb-32, register form, S=1)",
    encoding: Encoding {
        base: 0x0000_EBD0,
        width: 4,
        operand_fields: REG_W_S1_FIELDS,
    },
    operands: REG_W_S1_OPERANDS_WITH_C,
    setup: setup_reg_w_s1_with_c,
    execute: execute_thumb16,
    properties: RSBS_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 135 — MOVS/MVNS/ORNS.W register form S=1 (3 specs)
// ---------------------------------------------------------------------------
//
// Flag-setting register-form siblings to MOV/MVN/ORN.W. Same DataProcReg
// encoding shape with S=1 (hw1 bit 4 = 1).
//
// Bases (LSL #0 baked, hw2 = 0:imm3=0:Rd:imm2=0:type=00:Rm):
//   MOVS.W: 0x0000_EA5F  (Rn=15 baked; Rd = Rm; updates NZ; C preserved for LSL #0)
//   MVNS.W: 0x0000_EA7F  (Rn=15 baked; Rd = !Rm)
//   ORNS.W: 0x0000_EA70  (Rn variable; Rd = Rn | !Rm)
//
// Flag updates (LSL #0): N = bit31(result), Z = (result == 0),
//   C unchanged (shifter carry_out = carry_in), V unchanged.

// ===== MOVS.W / MVNS.W register form (Rn=15 baked) =====

const MOV_MVN_S_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const MOV_MVN_S_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_mov_mvn_s_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rm = ops[1] as u8;
    state.reg.write_reg(rm, ops[2] as u32);
}

fn prop_movs_w_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let result = pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
    {
        return Err(PropFailure::new("MOVS.W Rd/NZ != Rm / bit31 / ==0"));
    }
    Ok(())
}

fn prop_mvns_w_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let result = !pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
    {
        return Err(PropFailure::new("MVNS.W Rd/NZ != !Rm / bit31 / ==0"));
    }
    Ok(())
}

const MOVS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZ == (Rm, bit31, ==0)",
        check: PropertyCheck::Custom(prop_movs_w_full),
    },
    Property {
        name: "C unchanged (LSL #0 preserves C)",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const MVNS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZ == (!Rm, bit31, ==0)",
        check: PropertyCheck::Custom(prop_mvns_w_full),
    },
    Property {
        name: "C unchanged (LSL #0 preserves C)",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MOVS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOVS.W Rd, Rm (Thumb-32, register form, S=1)",
    encoding: Encoding {
        base: 0x0000_EA5F,
        width: 4,
        operand_fields: MOV_MVN_S_W_FIELDS,
    },
    operands: MOV_MVN_S_W_OPERANDS,
    setup: setup_mov_mvn_s_w,
    execute: execute_thumb16,
    properties: MOVS_W_PROPERTIES,
};

pub const MVNS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVNS.W Rd, Rm (Thumb-32, register form, S=1)",
    encoding: Encoding {
        base: 0x0000_EA7F,
        width: 4,
        operand_fields: MOV_MVN_S_W_FIELDS,
    },
    operands: MOV_MVN_S_W_OPERANDS,
    setup: setup_mov_mvn_s_w,
    execute: execute_thumb16,
    properties: MVNS_W_PROPERTIES,
};

// ===== ORNS.W register form (Rn variable) =====

const ORNS_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
];

const ORNS_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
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

fn setup_orns_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_orns_w_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let result = pre.reg.read_reg(rn) | !pre.reg.read_reg(rm);
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
    {
        return Err(PropFailure::new("ORNS.W Rd/NZ != (Rn | !Rm) / bit31 / ==0"));
    }
    Ok(())
}

const ORNS_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZ == (Rn | !Rm, bit31, ==0)",
        check: PropertyCheck::Custom(prop_orns_w_full),
    },
    Property {
        name: "C unchanged (LSL #0 preserves C)",
        check: PropertyCheck::FlagUnchanged(FLAG_C),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ORNS_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORNS.W Rd, Rn, Rm (Thumb-32, register form, S=1)",
    encoding: Encoding {
        base: 0x0000_EA70,
        width: 4,
        operand_fields: ORNS_W_FIELDS,
    },
    operands: ORNS_W_OPERANDS,
    setup: setup_orns_w,
    execute: execute_thumb16,
    properties: ORNS_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 136 — LDR.W register form T2 (M33-only)
// ---------------------------------------------------------------------------
//
// Thumb-32 LDR.W with register-offset addressing (T2 form). Same hw1
// shape as the imm forms but hw2[11]=0 selects the register form.
//
// Encoding (T2):
//   hw1 = 1111 1000 0101 Rn   (S=0, U=0, size=10 word, L=1)
//   hw2 = Rt 0 0 0 0 0 0 imm2 Rm
//
// In u32 (hw2 << 16) | hw1:
//   - Rn   at [3:0]   (4 bits)
//   - Rm   at [19:16] (4 bits)
//   - imm2 at [21:20] (2 bits, LSL shift amount, 0..=3; hw2[5:4])
//   - Rt   at [31:28] (4 bits)
//
// Base: u32 = 0x0000_F850.
//
// Operation:
//   addr = Rn + (Rm << imm2)
//   Rt   = memory_word[addr]
// Rn / Rm unchanged. PC += 4. No flag updates.
//
// Aliasing constraint: Rn != Rm is required to keep `addr` predictable.
// Rt / Rn / Rm are typed as `Immediate` with disjoint domains (encoded
// identically to Register fields, only the proptest strategy differs).
//
// Address alignment: Rm is seeded to `rm_word << 2` (always a multiple
// of 4), so `(Rm << imm2)` and hence `addr` is word-aligned for any
// imm2 in 0..=3.

const LDR_REG_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
    OperandField {
        name: "imm2",
        bits: &[BitRange { lsb: 20, width: 2 }],
    },
];

const LDR_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 8 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Immediate { min: 9, max: 12 },
    },
    OperandDef {
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_word",
        kind: OperandKind::Immediate { min: 0, max: 0x3F },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const LDR_REG_W_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldr_reg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let imm2 = ops[3] as u32;
    let rm_val = (ops[4] as u32) << 2; // multiple of 4 → addr word-aligned for any imm2
    let init_mem = ops[5] as u32;

    let rn_base = state.reg.pc.wrapping_add(LDR_REG_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    state.reg.r[rm] = rm_val;

    let addr = rn_base.wrapping_add(rm_val << imm2);
    bus.write32(&(), addr, init_mem)
        .expect("setup_ldr_reg_w: MockBus write32 must succeed");
}

fn prop_ldr_reg_w_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[5] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (reg) Rt != memory[Rn + (Rm << imm2)]",
        ))
    }
}

fn prop_ldr_reg_w_rn_rm_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    if rt != rn && post.reg.r[rn] != pre.reg.r[rn] {
        return Err(PropFailure::new("LDR.W (reg) must not modify Rn"));
    }
    if rt != rm && post.reg.r[rm] != pre.reg.r[rm] {
        return Err(PropFailure::new("LDR.W (reg) must not modify Rm"));
    }
    Ok(())
}

const LDR_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Rn + (Rm << imm2)]",
        check: PropertyCheck::Custom(prop_ldr_reg_w_result),
    },
    Property {
        name: "Rn / Rm unchanged (no writeback)",
        check: PropertyCheck::Custom(prop_ldr_reg_w_rn_rm_unchanged),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDR_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F850,
        width: 4,
        operand_fields: LDR_REG_W_FIELDS,
    },
    operands: LDR_REG_W_OPERANDS,
    setup: setup_ldr_reg_w,
    execute: execute_thumb16,
    properties: LDR_REG_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 137 — STR/LDRB/LDRH/STRB/STRH.W register form T2 (5 specs)
// ---------------------------------------------------------------------------
//
// Companions to LDR_REG_W (Step 136): Thumb-32 register-offset T2 form
// for word-store and byte/halfword load/store. Same hw1 shape as the
// imm forms but hw2[11]=0 selects the register form. hw2[11:6]=000000
// is required by the decoder.
//
// Bases (u32 = (hw2 << 16) | hw1):
//   STR.W   reg: 0x0000_F840  (size=10, L=0)
//   LDRB.W  reg: 0x0000_F810  (size=00, L=1)
//   LDRH.W  reg: 0x0000_F830  (size=01, L=1)
//   STRB.W  reg: 0x0000_F800  (size=00, L=0)
//   STRH.W  reg: 0x0000_F820  (size=01, L=0)
//
// In u32:
//   - Rn   at [3:0]   (4 bits)
//   - Rm   at [19:16] (4 bits)
//   - imm2 at [21:20] (2 bits, hw2[5:4])
//   - Rt   at [31:28] (4 bits)
//
// Operations: addr = Rn + (Rm << imm2);
//   STR.W:  memory_word[addr] = Rt
//   LDRB.W: Rt = zero_extend(memory_byte[addr])
//   LDRH.W: Rt = zero_extend(memory_halfword[addr])
//   STRB.W: memory_byte[addr] = Rt[7:0]
//   STRH.W: memory_halfword[addr] = Rt[15:0]
//
// Aliasing: Rt / Rn / Rm declared with disjoint Immediate domains
// (5/9/12-style ranges) so the runner never picks Rn == Rm.

const REG_W_T2_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
    OperandField {
        name: "imm2",
        bits: &[BitRange { lsb: 20, width: 2 }],
    },
];

// ===== STR.W register form (with init_Rt for store value) =====

const STR_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 8 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Immediate { min: 9, max: 12 },
    },
    OperandDef {
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_word",
        kind: OperandKind::Immediate { min: 0, max: 0x3F },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const REG_W_T2_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_str_reg_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let rm_val = (ops[4] as u32) << 2; // multiple of 4 → word-aligned
    let init_rt = ops[5] as u32;

    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc.wrapping_add(REG_W_T2_RN_BASE_OFFSET);
    state.reg.r[rm] = rm_val;
}

fn prop_str_reg_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let imm2 = ops[3] as u32;
    let addr = pre.reg.r[rn].wrapping_add(pre.reg.r[rm] << imm2);
    let expected = pre.reg.r[rt];
    if post_bus.peek_u32(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR.W (reg) memory_word[Rn + (Rm << imm2)] != Rt",
        ))
    }
}

const STR_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STR_REG_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn + (Rm << imm2)] == Rt",
    check: prop_str_reg_w_mem,
}];

pub const STR_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F840,
        width: 4,
        operand_fields: REG_W_T2_FIELDS,
    },
    operands: STR_REG_W_OPERANDS,
    setup: setup_str_reg_w,
    execute: execute_thumb16,
    properties: STR_REG_W_PROPERTIES,
};

// ===== LDRB.W register form (byte zero-extend load) =====

const LDRB_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 8 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Immediate { min: 9, max: 12 },
    },
    OperandDef {
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_byte",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

fn setup_ldrb_reg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let imm2 = ops[3] as u32;
    let rm_val = ops[4] as u32; // any value, no alignment for byte
    let init_mem = ops[5] as u8;

    let rn_base = state.reg.pc.wrapping_add(REG_W_T2_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    state.reg.r[rm] = rm_val;
    let addr = rn_base.wrapping_add(rm_val << imm2);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrb_reg_w: MockBus write8 must succeed");
}

fn prop_ldrb_reg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[5] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W (reg) Rt != zero_extend(memory_byte[addr])",
        ))
    }
}

const LDRB_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_byte[Rn + (Rm << imm2)])",
        check: PropertyCheck::Custom(prop_ldrb_reg_w_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRB_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F810,
        width: 4,
        operand_fields: REG_W_T2_FIELDS,
    },
    operands: LDRB_REG_W_OPERANDS,
    setup: setup_ldrb_reg_w,
    execute: execute_thumb16,
    properties: LDRB_REG_W_PROPERTIES,
};

// ===== LDRH.W register form (halfword zero-extend load) =====

const LDRH_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 8 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Immediate { min: 9, max: 12 },
    },
    OperandDef {
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_half",
        kind: OperandKind::Immediate { min: 0, max: 0x7F },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
];

fn setup_ldrh_reg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let imm2 = ops[3] as u32;
    let rm_val = (ops[4] as u32) << 1; // multiple of 2 → halfword-aligned
    let init_mem = ops[5] as u16;

    let rn_base = state.reg.pc.wrapping_add(REG_W_T2_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    state.reg.r[rm] = rm_val;
    let addr = rn_base.wrapping_add(rm_val << imm2);
    bus.write16(&(), addr, init_mem)
        .expect("setup_ldrh_reg_w: MockBus write16 must succeed");
}

fn prop_ldrh_reg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[5] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W (reg) Rt != zero_extend(memory_halfword[addr])",
        ))
    }
}

const LDRH_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_halfword[Rn + (Rm << imm2)])",
        check: PropertyCheck::Custom(prop_ldrh_reg_w_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRH_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F830,
        width: 4,
        operand_fields: REG_W_T2_FIELDS,
    },
    operands: LDRH_REG_W_OPERANDS,
    setup: setup_ldrh_reg_w,
    execute: execute_thumb16,
    properties: LDRH_REG_W_PROPERTIES,
};

// ===== STRB.W register form (byte store) =====

const STRB_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 8 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Immediate { min: 9, max: 12 },
    },
    OperandDef {
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_byte",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_strb_reg_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let rm_val = ops[4] as u32;
    let init_rt = ops[5] as u32;

    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc.wrapping_add(REG_W_T2_RN_BASE_OFFSET);
    state.reg.r[rm] = rm_val;
}

fn prop_strb_reg_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let imm2 = ops[3] as u32;
    let addr = pre.reg.r[rn].wrapping_add(pre.reg.r[rm] << imm2);
    let expected = pre.reg.r[rt] as u8;
    if post_bus.peek_u8(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRB.W (reg) memory_byte[Rn + (Rm << imm2)] != Rt[7:0]",
        ))
    }
}

const STRB_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STRB_REG_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn + (Rm << imm2)] == Rt[7:0]",
    check: prop_strb_reg_w_mem,
}];

pub const STRB_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F800,
        width: 4,
        operand_fields: REG_W_T2_FIELDS,
    },
    operands: STRB_REG_W_OPERANDS,
    setup: setup_strb_reg_w,
    execute: execute_thumb16,
    properties: STRB_REG_W_PROPERTIES,
};

// ===== STRH.W register form (halfword store) =====

const STRH_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 8 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Immediate { min: 9, max: 12 },
    },
    OperandDef {
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_half",
        kind: OperandKind::Immediate { min: 0, max: 0x7F },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_strh_reg_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let rm_val = (ops[4] as u32) << 1; // multiple of 2 → halfword-aligned
    let init_rt = ops[5] as u32;

    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc.wrapping_add(REG_W_T2_RN_BASE_OFFSET);
    state.reg.r[rm] = rm_val;
}

fn prop_strh_reg_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let imm2 = ops[3] as u32;
    let addr = pre.reg.r[rn].wrapping_add(pre.reg.r[rm] << imm2);
    let expected = pre.reg.r[rt] as u16;
    if post_bus.peek_u16(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH.W (reg) memory_halfword[Rn + (Rm << imm2)] != Rt[15:0]",
        ))
    }
}

const STRH_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STRH_REG_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_halfword[Rn + (Rm << imm2)] == Rt[15:0]",
    check: prop_strh_reg_w_mem,
}];

pub const STRH_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F820,
        width: 4,
        operand_fields: REG_W_T2_FIELDS,
    },
    operands: STRH_REG_W_OPERANDS,
    setup: setup_strh_reg_w,
    execute: execute_thumb16,
    properties: STRH_REG_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 138 — LDRSB.W / LDRSH.W register form T2 (2 specs)
// ---------------------------------------------------------------------------
//
// Signed-load companions to LDRB_REG_W / LDRH_REG_W (Step 137). Same
// T2 register-form encoding shape, only the S bit (hw1[8]) is set.
//
// Bases (u32 = (hw2 << 16) | hw1):
//   LDRSB.W reg: 0x0000_F910  (S=1, U=0, size=00, L=1)
//   LDRSH.W reg: 0x0000_F930  (S=1, U=0, size=01, L=1)
//
// Operations: addr = Rn + (Rm << imm2)
//   LDRSB.W: Rt = sign_extend(memory_byte[addr])
//   LDRSH.W: Rt = sign_extend(memory_halfword[addr])  (addr halfword-aligned)
//
// Same disjoint-domain trick as Step 136-137: Rt / Rn / Rm with
// non-overlapping ranges (5 / 9 / 12) to guarantee Rn != Rm.

const LDRSB_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 8 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Immediate { min: 9, max: 12 },
    },
    OperandDef {
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_byte",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

fn setup_ldrsb_reg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let imm2 = ops[3] as u32;
    let rm_val = ops[4] as u32; // any value, no alignment for byte
    let init_mem = ops[5] as u8;

    let rn_base = state.reg.pc.wrapping_add(REG_W_T2_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    state.reg.r[rm] = rm_val;
    let addr = rn_base.wrapping_add(rm_val << imm2);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrsb_reg_w: MockBus write8 must succeed");
}

fn prop_ldrsb_reg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[5] as u8;
    let expected = (init_mem as i8) as i32 as u32;
    if post.reg.r[rt] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W (reg) Rt != sign_extend(memory_byte[addr])",
        ))
    }
}

const LDRSB_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_byte[Rn + (Rm << imm2)])",
        check: PropertyCheck::Custom(prop_ldrsb_reg_w_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRSB_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F910,
        width: 4,
        operand_fields: REG_W_T2_FIELDS,
    },
    operands: LDRSB_REG_W_OPERANDS,
    setup: setup_ldrsb_reg_w,
    execute: execute_thumb16,
    properties: LDRSB_REG_W_PROPERTIES,
};

// ===== LDRSH.W register form (halfword sign-extend load) =====

const LDRSH_REG_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 8 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Immediate { min: 9, max: 12 },
    },
    OperandDef {
        name: "imm2",
        kind: OperandKind::Immediate { min: 0, max: 3 },
    },
    OperandDef {
        name: "rm_half",
        kind: OperandKind::Immediate { min: 0, max: 0x7F },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
];

fn setup_ldrsh_reg_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let rm = ops[2] as usize;
    let imm2 = ops[3] as u32;
    let rm_val = (ops[4] as u32) << 1; // multiple of 2 → halfword-aligned
    let init_mem = ops[5] as u16;

    let rn_base = state.reg.pc.wrapping_add(REG_W_T2_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    state.reg.r[rm] = rm_val;
    let addr = rn_base.wrapping_add(rm_val << imm2);
    bus.write16(&(), addr, init_mem)
        .expect("setup_ldrsh_reg_w: MockBus write16 must succeed");
}

fn prop_ldrsh_reg_w_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[5] as u16;
    let expected = (init_mem as i16) as i32 as u32;
    if post.reg.r[rt] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH.W (reg) Rt != sign_extend(memory_halfword[addr])",
        ))
    }
}

const LDRSH_REG_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_halfword[Rn + (Rm << imm2)])",
        check: PropertyCheck::Custom(prop_ldrsh_reg_w_result),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRSH_REG_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [Rn, Rm, LSL #imm2] (Thumb-32, T2 register)",
    encoding: Encoding {
        base: 0x0000_F930,
        width: 4,
        operand_fields: REG_W_T2_FIELDS,
    },
    operands: LDRSH_REG_W_OPERANDS,
    setup: setup_ldrsh_reg_w,
    execute: execute_thumb16,
    properties: LDRSH_REG_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 139 — LDR.W T4 pre-index / post-index writeback (2 specs)
// ---------------------------------------------------------------------------
//
// Thumb-32 LDR.W with writeback addressing modes — first port of the
// W=1 (writeback) T4 form. The decoder rejects Rt==Rn at decode time
// (UNPREDICTABLE), so we use the disjoint-domain trick (Rt in 0..=4,
// Rn in 5..=12) to keep them distinct.
//
// Encoding (T4, S=0, U=0 in hw1, L=1):
//   hw1 = 1111 1000 0101 Rn        (size=10 word)
//   hw2 = Rt 1 P U W imm8          (bit 11 = 1)
//
// Pre-index (P=1, U=1, W=1):
//   hw2 = Rt 1 1 1 1 imm8 = (Rt << 12) | 0x0F00 | imm8
//   u32 base (Rt=0, Rn=0, imm8=0) = 0x0F00_F850
// Post-index (P=0, U=1, W=1):
//   hw2 = Rt 1 0 1 1 imm8 = (Rt << 12) | 0x0B00 | imm8
//   u32 base = 0x0B00_F850
//
// In u32:
//   - Rn   at [3:0]   (4 bits)
//   - imm8 at [23:16] (8 bits, full raw byte offset)
//   - Rt   at [31:28] (4 bits)
//
// Operations (U=1, positive offset):
//   Pre  (P=1, W=1): offset_addr = Rn + imm8; Rn ← offset_addr;
//                    Rt ← mem32[offset_addr]
//   Post (P=0, W=1): addr = Rn; Rt ← mem32[Rn]; Rn ← Rn + imm8
//
// PC += 4. No flag updates.

const LDR_WB_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const LDR_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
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

const LDR_WB_W_RN_BASE_OFFSET: u32 = 0x1000;

// ===== LDR pre-index writeback =====

fn setup_ldr_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u32;

    let rn_base = state.reg.pc.wrapping_add(LDR_WB_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm8); // pre-index address
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldr_pre_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_pre_w_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (pre-index) Rt != memory_word[Rn + imm8]",
        ))
    }
}

fn prop_ldr_pre_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (pre-index) Rn writeback != Rn + imm8",
        ))
    }
}

const LDR_PRE_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory_word[Rn + imm8]",
        check: PropertyCheck::Custom(prop_ldr_pre_w_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_ldr_pre_w_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDR_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index writeback)",
    encoding: Encoding {
        base: 0x0F00_F850,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: LDR_WB_W_OPERANDS,
    setup: setup_ldr_pre_w,
    execute: execute_thumb16,
    properties: LDR_PRE_W_PROPERTIES,
};

// ===== LDR post-index writeback =====

fn setup_ldr_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u32;

    let rn_base = state.reg.pc.wrapping_add(LDR_WB_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    // Post-index loads from Rn (pre-writeback), so write init_mem at rn_base.
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), rn_base.wrapping_add(i as u32), *b)
            .expect("setup_ldr_post_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_post_w_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDR.W (post-index) Rt != memory_word[Rn]"))
    }
}

fn prop_ldr_post_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (post-index) Rn writeback != Rn + imm8",
        ))
    }
}

const LDR_POST_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory_word[Rn]",
        check: PropertyCheck::Custom(prop_ldr_post_w_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_ldr_post_w_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDR_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index writeback)",
    encoding: Encoding {
        base: 0x0B00_F850,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: LDR_WB_W_OPERANDS,
    setup: setup_ldr_post_w,
    execute: execute_thumb16,
    properties: LDR_POST_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 140 — STR.W T4 pre-index / post-index writeback (2 specs)
// ---------------------------------------------------------------------------
//
// Store companions to LDR_PRE_W / LDR_POST_W (Step 139). Same T4 shape
// with L=0.
//
// Bases:
//   STR.W pre-index  ([Rn, #imm8]!): 0x0F00_F840 (P=1, U=1, W=1)
//   STR.W post-index ([Rn], #imm8):  0x0B00_F840 (P=0, U=1, W=1)
//
// Operations (U=1, word-aligned imm8 = imm8_word*4):
//   Pre:  offset_addr = Rn + imm8; Rn ← offset_addr; mem32[offset_addr] = Rt
//   Post: mem32[Rn] = Rt; Rn ← Rn + imm8
//
// Disjoint-domain trick: Rt in 0..=4, Rn in 5..=12 (decoder rejects Rt==Rn
// for writeback forms).

const STR_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STR_WB_W_RN_BASE_OFFSET: u32 = 0x1000;

// ===== STR pre-index writeback =====

fn setup_str_pre_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc.wrapping_add(STR_WB_W_RN_BASE_OFFSET);
}

fn prop_str_pre_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_add(imm8);
    let expected = pre.reg.r[rt];
    if post_bus.peek_u32(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR.W (pre-index) memory_word[Rn + imm8] != Rt",
        ))
    }
}

fn prop_str_pre_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR.W (pre-index) Rn writeback != Rn + imm8",
        ))
    }
}

const STR_PRE_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_str_pre_w_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STR_PRE_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn + imm8] == Rt",
    check: prop_str_pre_w_mem,
}];

pub const STR_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index writeback)",
    encoding: Encoding {
        base: 0x0F00_F840,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: STR_WB_W_OPERANDS,
    setup: setup_str_pre_w,
    execute: execute_thumb16,
    properties: STR_PRE_W_PROPERTIES,
};

// ===== STR post-index writeback =====

fn setup_str_post_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc.wrapping_add(STR_WB_W_RN_BASE_OFFSET);
}

fn prop_str_post_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let addr = pre.reg.r[rn]; // post-index stores at Rn (pre-writeback)
    let expected = pre.reg.r[rt];
    if post_bus.peek_u32(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STR.W (post-index) memory_word[Rn] != Rt"))
    }
}

fn prop_str_post_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR.W (post-index) Rn writeback != Rn + imm8",
        ))
    }
}

const STR_POST_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_str_post_w_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STR_POST_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn] == Rt",
    check: prop_str_post_w_mem,
}];

pub const STR_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index writeback)",
    encoding: Encoding {
        base: 0x0B00_F840,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: STR_WB_W_OPERANDS,
    setup: setup_str_post_w,
    execute: execute_thumb16,
    properties: STR_POST_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 141 — LDRB/LDRH/STRB/STRH.W T4 writeback (8 specs)
// ---------------------------------------------------------------------------
//
// Byte and halfword companions to LDR/STR pre/post writeback (Steps
// 139-140). Same T4 shape, only size and L differ.
//
// Bases (u32 = (hw2 << 16) | hw1):
//   LDRB pre:  0x0F00_F810   LDRB post:  0x0B00_F810
//   LDRH pre:  0x0F00_F830   LDRH post:  0x0B00_F830
//   STRB pre:  0x0F00_F800   STRB post:  0x0B00_F800
//   STRH pre:  0x0F00_F820   STRH post:  0x0B00_F820
//
// Disjoint-domain trick: Rt in 0..=4, Rn in 5..=12.

// ===== LDRB pre/post =====

const LDRB_WB_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const LDRB_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const WB_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrb_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc.wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm8);
    bus.write8(&(), addr, init_mem).expect("setup_ldrb_pre_w");
}

fn setup_ldrb_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc.wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    bus.write8(&(), rn_base, init_mem)
        .expect("setup_ldrb_post_w");
}

fn prop_ldrb_wb_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRB.W (writeback) Rt != zero_extend(byte)",
        ))
    }
}

fn prop_ldrb_h_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRB/H.W (writeback) Rn != Rn + imm8"))
    }
}

const LDRB_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_byte[addr])",
        check: PropertyCheck::Custom(prop_ldrb_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_ldrb_h_wb_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRB_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index)",
    encoding: Encoding {
        base: 0x0F00_F810,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRB_WB_W_OPERANDS,
    setup: setup_ldrb_pre_w,
    execute: execute_thumb16,
    properties: LDRB_WB_W_PROPERTIES,
};

pub const LDRB_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index)",
    encoding: Encoding {
        base: 0x0B00_F810,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRB_WB_W_OPERANDS,
    setup: setup_ldrb_post_w,
    execute: execute_thumb16,
    properties: LDRB_WB_W_PROPERTIES,
};

// ===== LDRH pre/post =====

const LDRH_WB_W_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 28, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 16, width: 8 }],
    },
];

const LDRH_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
];

fn setup_ldrh_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc.wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_pre_w: MockBus write8 must succeed");
    }
}

fn setup_ldrh_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc.wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), rn_base.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_post_w: MockBus write8 must succeed");
    }
}

fn prop_ldrh_wb_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH.W (writeback) Rt != zero_extend(halfword)",
        ))
    }
}

fn prop_ldrh_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRH.W (writeback) Rn != Rn + imm8"))
    }
}

const LDRH_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_halfword[addr])",
        check: PropertyCheck::Custom(prop_ldrh_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_ldrh_wb_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRH_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index)",
    encoding: Encoding {
        base: 0x0F00_F830,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRH_WB_W_OPERANDS,
    setup: setup_ldrh_pre_w,
    execute: execute_thumb16,
    properties: LDRH_WB_W_PROPERTIES,
};

pub const LDRH_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index)",
    encoding: Encoding {
        base: 0x0B00_F830,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRH_WB_W_OPERANDS,
    setup: setup_ldrh_post_w,
    execute: execute_thumb16,
    properties: LDRH_WB_W_PROPERTIES,
};

// ===== STRB pre/post =====

const STRB_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_strb_wb_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc.wrapping_add(WB_RN_BASE_OFFSET);
}

fn prop_strb_pre_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_add(imm8);
    let expected = pre.reg.r[rt] as u8;
    if post_bus.peek_u8(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRB.W (pre) memory_byte[Rn + imm8] != Rt[7:0]",
        ))
    }
}

fn prop_strb_post_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let addr = pre.reg.r[rn];
    let expected = pre.reg.r[rt] as u8;
    if post_bus.peek_u8(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRB.W (post) memory_byte[Rn] != Rt[7:0]"))
    }
}

fn prop_strb_h_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRB/H.W (writeback) Rn != Rn + imm8"))
    }
}

const STRB_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_strb_h_wb_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STRB_PRE_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn + imm8] == Rt[7:0]",
    check: prop_strb_pre_w_mem,
}];

pub const STRB_POST_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn] == Rt[7:0]",
    check: prop_strb_post_w_mem,
}];

pub const STRB_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index)",
    encoding: Encoding {
        base: 0x0F00_F800,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: STRB_WB_W_OPERANDS,
    setup: setup_strb_wb_w,
    execute: execute_thumb16,
    properties: STRB_WB_W_PROPERTIES,
};

pub const STRB_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index)",
    encoding: Encoding {
        base: 0x0B00_F800,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: STRB_WB_W_OPERANDS,
    setup: setup_strb_wb_w,
    execute: execute_thumb16,
    properties: STRB_WB_W_PROPERTIES,
};

// ===== STRH pre/post =====

const STRH_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_strh_wb_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc.wrapping_add(WB_RN_BASE_OFFSET);
}

fn prop_strh_pre_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_add(imm8);
    let expected = pre.reg.r[rt] as u16;
    if post_bus.peek_u16(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH.W (pre) memory_halfword[Rn + imm8] != Rt[15:0]",
        ))
    }
}

fn prop_strh_post_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let addr = pre.reg.r[rn];
    let expected = pre.reg.r[rt] as u16;
    if post_bus.peek_u16(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH.W (post) memory_halfword[Rn] != Rt[15:0]",
        ))
    }
}

fn prop_strh_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRH.W (writeback) Rn != Rn + imm8"))
    }
}

const STRH_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_strh_wb_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STRH_PRE_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_halfword[Rn + imm8] == Rt[15:0]",
    check: prop_strh_pre_w_mem,
}];

pub const STRH_POST_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_halfword[Rn] == Rt[15:0]",
    check: prop_strh_post_w_mem,
}];

pub const STRH_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index)",
    encoding: Encoding {
        base: 0x0F00_F820,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: STRH_WB_W_OPERANDS,
    setup: setup_strh_wb_w,
    execute: execute_thumb16,
    properties: STRH_WB_W_PROPERTIES,
};

pub const STRH_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index)",
    encoding: Encoding {
        base: 0x0B00_F820,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: STRH_WB_W_OPERANDS,
    setup: setup_strh_wb_w,
    execute: execute_thumb16,
    properties: STRH_WB_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 142 — LDRSB / LDRSH.W T4 writeback (4 specs)
// ---------------------------------------------------------------------------
//
// Signed-load writeback companions to LDRB/LDRH (Step 141). Same T4
// shape with S=1 (sign-extend on load).
//
// Bases:
//   LDRSB.W pre  ([Rn, #imm8]!): 0x0F00_F910 (P=1, U=1, W=1)
//   LDRSB.W post ([Rn], #imm8):  0x0B00_F910 (P=0, U=1, W=1)
//   LDRSH.W pre  ([Rn, #imm8]!): 0x0F00_F930
//   LDRSH.W post ([Rn], #imm8):  0x0B00_F930
//
// Operations:
//   Pre:  offset_addr = Rn + imm8; Rn ← offset_addr;
//         Rt ← sign_extend(memN[offset_addr])
//   Post: addr = Rn; Rt ← sign_extend(memN[Rn]); Rn ← Rn + imm8
//
// LDRSH requires halfword alignment (imm8_half*2). LDRSB has no
// alignment constraint.

// ===== LDRSB pre/post (full byte imm8, no alignment) =====

const LDRSB_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_byte",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const LDRS_WB_RN_BASE_OFFSET: u32 = 0x1000;

fn setup_ldrsb_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc.wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm8);
    bus.write8(&(), addr, init_mem).expect("setup_ldrsb_pre_w");
}

fn setup_ldrsb_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc.wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    bus.write8(&(), rn_base, init_mem)
        .expect("setup_ldrsb_post_w");
}

fn prop_ldrsb_wb_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u8;
    let expected = (init_mem as i8) as i32 as u32;
    if post.reg.r[rt] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSB.W (writeback) Rt != sign_extend(byte)",
        ))
    }
}

fn prop_ldrsb_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRSB.W (writeback) Rn != Rn + imm8"))
    }
}

const LDRSB_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_byte[addr])",
        check: PropertyCheck::Custom(prop_ldrsb_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_ldrsb_wb_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRSB_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index)",
    encoding: Encoding {
        base: 0x0F00_F910,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRSB_WB_W_OPERANDS,
    setup: setup_ldrsb_pre_w,
    execute: execute_thumb16,
    properties: LDRSB_WB_W_PROPERTIES,
};

pub const LDRSB_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index)",
    encoding: Encoding {
        base: 0x0B00_F910,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRSB_WB_W_OPERANDS,
    setup: setup_ldrsb_post_w,
    execute: execute_thumb16,
    properties: LDRSB_WB_W_PROPERTIES,
};

// ===== LDRSH pre/post (halfword-aligned imm8) =====

const LDRSH_WB_W_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 4 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Immediate { min: 5, max: 12 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_half",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0xFFFF,
        },
    },
];

fn setup_ldrsh_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc.wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_pre_w: MockBus write8 must succeed");
    }
}

fn setup_ldrsh_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc.wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), rn_base.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_post_w: MockBus write8 must succeed");
    }
}

fn prop_ldrsh_wb_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u16;
    let expected = (init_mem as i16) as i32 as u32;
    if post.reg.r[rt] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH.W (writeback) Rt != sign_extend(halfword)",
        ))
    }
}

fn prop_ldrsh_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_add(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRSH.W (writeback) Rn != Rn + imm8"))
    }
}

const LDRSH_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_halfword[addr])",
        check: PropertyCheck::Custom(prop_ldrsh_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn + imm8",
        check: PropertyCheck::Custom(prop_ldrsh_wb_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRSH_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [Rn, #imm8]! (Thumb-32, T4 pre-index)",
    encoding: Encoding {
        base: 0x0F00_F930,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRSH_WB_W_OPERANDS,
    setup: setup_ldrsh_pre_w,
    execute: execute_thumb16,
    properties: LDRSH_WB_W_PROPERTIES,
};

pub const LDRSH_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [Rn], #imm8 (Thumb-32, T4 post-index)",
    encoding: Encoding {
        base: 0x0B00_F930,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRSH_WB_W_OPERANDS,
    setup: setup_ldrsh_post_w,
    execute: execute_thumb16,
    properties: LDRSH_WB_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 143 — LDR.W T4 negative-offset writeback (2 specs)
// ---------------------------------------------------------------------------
//
// Negative-offset companions to LDR_PRE_W / LDR_POST_W (Step 139).
// Same T4 shape with U=0 (subtract instead of add).
//
// hw2[11:8] dispatch:
//   1101 (0xD) = pre,  U=0, W=1
//   1001 (0x9) = post, U=0, W=1
//
// Bases:
//   LDR.W neg-pre  ([Rn, #-imm8]!): 0x0D00_F850
//   LDR.W neg-post ([Rn], #-imm8):  0x0900_F850
//
// Operations (U=0, word-aligned imm8 = imm8_word*4):
//   Pre:  offset_addr = Rn - imm8; Rn ← offset_addr; Rt ← mem32[offset_addr]
//   Post: addr = Rn; Rt ← mem32[Rn]; Rn ← Rn - imm8

// ===== LDR neg-pre =====

fn setup_ldr_neg_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u32;
    let rn_base = state.reg.pc.wrapping_add(LDR_WB_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldr_neg_pre_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_neg_pre_w_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (neg-pre) Rt != memory_word[Rn - imm8]",
        ))
    }
}

fn prop_ldr_neg_pre_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (neg-pre) Rn writeback != Rn - imm8",
        ))
    }
}

const LDR_NEG_PRE_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory_word[Rn - imm8]",
        check: PropertyCheck::Custom(prop_ldr_neg_pre_w_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_ldr_neg_pre_w_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDR_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F850,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: LDR_WB_W_OPERANDS,
    setup: setup_ldr_neg_pre_w,
    execute: execute_thumb16,
    properties: LDR_NEG_PRE_W_PROPERTIES,
};

// ===== LDR neg-post =====

fn setup_ldr_neg_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u32;
    let rn_base = state.reg.pc.wrapping_add(LDR_WB_W_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), rn_base.wrapping_add(i as u32), *b)
            .expect("setup_ldr_neg_post_w: MockBus write8 must succeed");
    }
}

fn prop_ldr_neg_post_w_rt_loaded(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let init_mem = ops[3] as u32;
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDR.W (neg-post) Rt != memory_word[Rn]"))
    }
}

fn prop_ldr_neg_post_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR.W (neg-post) Rn writeback != Rn - imm8",
        ))
    }
}

const LDR_NEG_POST_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory_word[Rn]",
        check: PropertyCheck::Custom(prop_ldr_neg_post_w_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_ldr_neg_post_w_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDR_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F850,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: LDR_WB_W_OPERANDS,
    setup: setup_ldr_neg_post_w,
    execute: execute_thumb16,
    properties: LDR_NEG_POST_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 144 — STR.W T4 negative-offset writeback (2 specs)
// ---------------------------------------------------------------------------
//
// Negative-offset store companions to LDR_NEG_PRE_W / LDR_NEG_POST_W
// (Step 143). Same T4 shape with L=0.
//
// Bases:
//   STR.W neg-pre  ([Rn, #-imm8]!): 0x0D00_F840 (P=1, U=0, W=1)
//   STR.W neg-post ([Rn], #-imm8):  0x0900_F840 (P=0, U=0, W=1)
//
// Operations (word-aligned imm8 = imm8_word*4):
//   Pre:  offset_addr = Rn - imm8; Rn ← offset_addr; mem32[offset_addr] = Rt
//   Post: mem32[Rn] = Rt; Rn ← Rn - imm8

fn setup_str_neg_pre_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc.wrapping_add(STR_WB_W_RN_BASE_OFFSET);
}

fn prop_str_neg_pre_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_sub(imm8);
    let expected = pre.reg.r[rt];
    if post_bus.peek_u32(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR.W (neg-pre) memory_word[Rn - imm8] != Rt",
        ))
    }
}

fn prop_str_neg_pre_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR.W (neg-pre) Rn writeback != Rn - imm8",
        ))
    }
}

const STR_NEG_PRE_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_str_neg_pre_w_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STR_NEG_PRE_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn - imm8] == Rt",
    check: prop_str_neg_pre_w_mem,
}];

pub const STR_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F840,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: STR_WB_W_OPERANDS,
    setup: setup_str_neg_pre_w,
    execute: execute_thumb16,
    properties: STR_NEG_PRE_W_PROPERTIES,
};

// ===== STR neg-post =====

fn setup_str_neg_post_w(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let init_rt = ops[3] as u32;
    state.reg.r[rt] = init_rt;
    state.reg.r[rn] = state.reg.pc.wrapping_add(STR_WB_W_RN_BASE_OFFSET);
}

fn prop_str_neg_post_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let addr = pre.reg.r[rn]; // post-index stores at Rn (pre-writeback)
    let expected = pre.reg.r[rt];
    if post_bus.peek_u32(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STR.W (neg-post) memory_word[Rn] != Rt"))
    }
}

fn prop_str_neg_post_w_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR.W (neg-post) Rn writeback != Rn - imm8",
        ))
    }
}

const STR_NEG_POST_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_str_neg_post_w_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STR_NEG_POST_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_word[Rn] == Rt",
    check: prop_str_neg_post_w_mem,
}];

pub const STR_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F840,
        width: 4,
        operand_fields: LDR_WB_W_FIELDS,
    },
    operands: STR_WB_W_OPERANDS,
    setup: setup_str_neg_post_w,
    execute: execute_thumb16,
    properties: STR_NEG_POST_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 145 — LDRB/LDRH/STRB/STRH.W T4 negative-offset writeback (8)
// ---------------------------------------------------------------------------
//
// Negative-offset companions to Step 141 (positive-offset byte/halfword
// writeback). hw2[11:8] = 0xD (neg-pre) or 0x9 (neg-post).
//
// Bases:
//   LDRB neg-pre/post:  0x0D00_F810 / 0x0900_F810
//   LDRH neg-pre/post:  0x0D00_F830 / 0x0900_F830
//   STRB neg-pre/post:  0x0D00_F800 / 0x0900_F800
//   STRH neg-pre/post:  0x0D00_F820 / 0x0900_F820
//
// Operations:
//   Pre:  offset_addr = Rn - imm8; Rn ← offset_addr; access at offset_addr
//   Post: access at Rn; Rn ← Rn - imm8

// ===== LDRB neg-pre/post =====

fn setup_ldrb_neg_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc.wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrb_neg_pre_w");
}

fn setup_ldrb_neg_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc.wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    bus.write8(&(), rn_base, init_mem)
        .expect("setup_ldrb_neg_post_w");
}

fn prop_ldrb_h_neg_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRB/H.W (neg writeback) Rn != Rn - imm8"))
    }
}

const LDRB_NEG_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_byte[addr])",
        check: PropertyCheck::Custom(prop_ldrb_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_ldrb_h_neg_wb_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRB_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F810,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRB_WB_W_OPERANDS,
    setup: setup_ldrb_neg_pre_w,
    execute: execute_thumb16,
    properties: LDRB_NEG_WB_W_PROPERTIES,
};

pub const LDRB_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F810,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRB_WB_W_OPERANDS,
    setup: setup_ldrb_neg_post_w,
    execute: execute_thumb16,
    properties: LDRB_NEG_WB_W_PROPERTIES,
};

// ===== LDRH neg-pre/post =====

fn setup_ldrh_neg_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc.wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_neg_pre_w: MockBus write8 must succeed");
    }
}

fn setup_ldrh_neg_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc.wrapping_add(WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), rn_base.wrapping_add(i as u32), *b)
            .expect("setup_ldrh_neg_post_w: MockBus write8 must succeed");
    }
}

fn prop_ldrh_neg_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRH.W (neg writeback) Rn != Rn - imm8"))
    }
}

const LDRH_NEG_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory_halfword[addr])",
        check: PropertyCheck::Custom(prop_ldrh_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_ldrh_neg_wb_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRH_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F830,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRH_WB_W_OPERANDS,
    setup: setup_ldrh_neg_pre_w,
    execute: execute_thumb16,
    properties: LDRH_NEG_WB_W_PROPERTIES,
};

pub const LDRH_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F830,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRH_WB_W_OPERANDS,
    setup: setup_ldrh_neg_post_w,
    execute: execute_thumb16,
    properties: LDRH_NEG_WB_W_PROPERTIES,
};

// ===== STRB neg-pre/post =====

fn prop_strb_neg_pre_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_sub(imm8);
    let expected = pre.reg.r[rt] as u8;
    if post_bus.peek_u8(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRB.W (neg-pre) memory_byte[Rn - imm8] != Rt[7:0]",
        ))
    }
}

fn prop_strb_neg_post_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let addr = pre.reg.r[rn];
    let expected = pre.reg.r[rt] as u8;
    if post_bus.peek_u8(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRB.W (neg-post) memory_byte[Rn] != Rt[7:0]",
        ))
    }
}

fn prop_strb_h_neg_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRB/H.W (neg writeback) Rn != Rn - imm8"))
    }
}

const STRB_NEG_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_strb_h_neg_wb_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STRB_NEG_PRE_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn - imm8] == Rt[7:0]",
    check: prop_strb_neg_pre_w_mem,
}];

pub const STRB_NEG_POST_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte[Rn] == Rt[7:0]",
    check: prop_strb_neg_post_w_mem,
}];

pub const STRB_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F800,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: STRB_WB_W_OPERANDS,
    setup: setup_strb_wb_w,
    execute: execute_thumb16,
    properties: STRB_NEG_WB_W_PROPERTIES,
};

pub const STRB_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F800,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: STRB_WB_W_OPERANDS,
    setup: setup_strb_wb_w,
    execute: execute_thumb16,
    properties: STRB_NEG_WB_W_PROPERTIES,
};

// ===== STRH neg-pre/post =====

fn prop_strh_neg_pre_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let addr = pre.reg.r[rn].wrapping_sub(imm8);
    let expected = pre.reg.r[rt] as u16;
    if post_bus.peek_u16(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH.W (neg-pre) memory_halfword[Rn - imm8] != Rt[15:0]",
        ))
    }
}

fn prop_strh_neg_post_w_mem(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[0] as usize;
    let rn = ops[1] as usize;
    let addr = pre.reg.r[rn];
    let expected = pre.reg.r[rt] as u16;
    if post_bus.peek_u16(addr) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH.W (neg-post) memory_halfword[Rn] != Rt[15:0]",
        ))
    }
}

fn prop_strh_neg_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRH.W (neg writeback) Rn != Rn - imm8"))
    }
}

const STRH_NEG_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_strh_neg_wb_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const STRH_NEG_PRE_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_halfword[Rn - imm8] == Rt[15:0]",
    check: prop_strh_neg_pre_w_mem,
}];

pub const STRH_NEG_POST_W_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_halfword[Rn] == Rt[15:0]",
    check: prop_strh_neg_post_w_mem,
}];

pub const STRH_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F820,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: STRH_WB_W_OPERANDS,
    setup: setup_strh_wb_w,
    execute: execute_thumb16,
    properties: STRH_NEG_WB_W_PROPERTIES,
};

pub const STRH_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F820,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: STRH_WB_W_OPERANDS,
    setup: setup_strh_wb_w,
    execute: execute_thumb16,
    properties: STRH_NEG_WB_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 146 — LDRSB / LDRSH.W T4 negative-offset writeback (4 specs)
// ---------------------------------------------------------------------------
//
// Signed-load negative-offset writeback companions to Step 142.
// Same T4 shape with U=0, S=1.
//
// Bases:
//   LDRSB.W neg-pre/post: 0x0D00_F910 / 0x0900_F910
//   LDRSH.W neg-pre/post: 0x0D00_F930 / 0x0900_F930
//
// Operations:
//   Pre:  offset_addr = Rn - imm8; Rn ← offset_addr;
//         Rt ← sign_extend(memN[offset_addr])
//   Post: addr = Rn; Rt ← sign_extend(memN[Rn]); Rn ← Rn - imm8

// ===== LDRSB neg-pre/post =====

fn setup_ldrsb_neg_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc.wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrsb_neg_pre_w");
}

fn setup_ldrsb_neg_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u8;
    let rn_base = state.reg.pc.wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    bus.write8(&(), rn_base, init_mem)
        .expect("setup_ldrsb_neg_post_w");
}

fn prop_ldrsb_neg_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRSB.W (neg writeback) Rn != Rn - imm8"))
    }
}

const LDRSB_NEG_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_byte[addr])",
        check: PropertyCheck::Custom(prop_ldrsb_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_ldrsb_neg_wb_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRSB_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F910,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRSB_WB_W_OPERANDS,
    setup: setup_ldrsb_neg_pre_w,
    execute: execute_thumb16,
    properties: LDRSB_NEG_WB_W_PROPERTIES,
};

pub const LDRSB_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F910,
        width: 4,
        operand_fields: LDRB_WB_W_FIELDS,
    },
    operands: LDRSB_WB_W_OPERANDS,
    setup: setup_ldrsb_neg_post_w,
    execute: execute_thumb16,
    properties: LDRSB_NEG_WB_W_PROPERTIES,
};

// ===== LDRSH neg-pre/post =====

fn setup_ldrsh_neg_pre_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc.wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_sub(imm8);
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), addr.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_neg_pre_w: MockBus write8 must succeed");
    }
}

fn setup_ldrsh_neg_post_w(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as usize;
    let init_mem = ops[3] as u16;
    let rn_base = state.reg.pc.wrapping_add(LDRS_WB_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    // Write byte-by-byte for unaligned-address support.
    for (i, b) in init_mem.to_le_bytes().iter().enumerate() {
        bus.write8(&(), rn_base.wrapping_add(i as u32), *b)
            .expect("setup_ldrsh_neg_post_w: MockBus write8 must succeed");
    }
}

fn prop_ldrsh_neg_wb_rn_writeback(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[1] as usize;
    let imm8 = ops[2] as u32;
    let expected = pre.reg.r[rn].wrapping_sub(imm8);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LDRSH.W (neg writeback) Rn != Rn - imm8"))
    }
}

const LDRSH_NEG_WB_W_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory_halfword[addr])",
        check: PropertyCheck::Custom(prop_ldrsh_wb_rt_loaded),
    },
    Property {
        name: "Rn writeback == Rn - imm8",
        check: PropertyCheck::Custom(prop_ldrsh_neg_wb_rn_writeback),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LDRSH_NEG_PRE_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [Rn, #-imm8]! (Thumb-32, T4 neg-pre)",
    encoding: Encoding {
        base: 0x0D00_F930,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRSH_WB_W_OPERANDS,
    setup: setup_ldrsh_neg_pre_w,
    execute: execute_thumb16,
    properties: LDRSH_NEG_WB_W_PROPERTIES,
};

pub const LDRSH_NEG_POST_W: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH.W Rt, [Rn], #-imm8 (Thumb-32, T4 neg-post)",
    encoding: Encoding {
        base: 0x0900_F930,
        width: 4,
        operand_fields: LDRH_WB_W_FIELDS,
    },
    operands: LDRSH_WB_W_OPERANDS,
    setup: setup_ldrsh_neg_post_w,
    execute: execute_thumb16,
    properties: LDRSH_NEG_WB_W_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 147 — LSL.W Rd, Rm, #imm5 register-form shift (1 spec)
// ---------------------------------------------------------------------------
//
// Thumb-32 LSL by immediate (DataProcReg op4=0010 with Rn=15, type=00,
// imm5 in 1..=31). Same encoding base as MOV.W (Rn=15 baked) — only
// imm3/imm2 carry a non-zero shift amount.
//
// Encoding (T2):
//   hw1 = 1110 1010 0100 1111   = 0xEA4F (S=0, op4=0010, Rn=15)
//   hw2 = 0 imm3 Rd imm2 00 Rm  (type=00 LSL)
//
// In u32 (hw2 << 16) | hw1:
//   - Rd   at [27:24] (4 bits)
//   - Rm   at [19:16] (4 bits)
//   - imm3 at [30:28] (3 bits, high part of imm5)
//   - imm2 at [23:22] (2 bits, low part of imm5)
//   - type at [21:20] = 00 (LSL, baked into base)
//
// Base: u32 = 0x0000_EA4F.
//
// Operand `imm5` declared as a split field across [30:28] and [23:22]
// so the framework concatenates the value MSB-first: imm5 = imm3:imm2.
//
// Operation:
//   Rd = Rm << imm5
// (S=0 → no flag updates.) imm5 restricted to 1..=31; imm5=0 is the
// MOV (no-shift) form already covered by MOV_W.

const LSL_W_IMM_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
    OperandField {
        name: "imm5",
        bits: &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ],
    },
];

const LSL_W_IMM_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 1, max: 31 },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_lsl_w_imm(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rm = ops[1] as u8;
    state.reg.write_reg(rm, ops[3] as u32);
}

fn prop_lsl_w_imm_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let expected = pre.reg.read_reg(rm) << imm5;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LSL.W imm Rd != Rm << imm5"))
    }
}

fn prop_lsl_w_imm_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("LSL.W imm must not modify Rm (Rd != Rm)"))
    }
}

const LSL_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rm << imm5",
        check: PropertyCheck::Custom(prop_lsl_w_imm_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_lsl_w_imm_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LSL_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "LSL.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-immediate)",
    encoding: Encoding {
        base: 0x0000_EA4F,
        width: 4,
        operand_fields: LSL_W_IMM_FIELDS,
    },
    operands: LSL_W_IMM_OPERANDS,
    setup: setup_lsl_w_imm,
    execute: execute_thumb16,
    properties: LSL_W_IMM_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 148 — LSR/ASR/ROR.W Rd, Rm, #imm5 register-form shift (3 specs)
// ---------------------------------------------------------------------------
//
// Companions to LSL_W_IMM (Step 147). Same encoding shape with the
// type field at u32[21:20] selecting the shift kind:
//   00 LSL (Step 147)
//   01 LSR
//   10 ASR
//   11 ROR
//
// Bases (u32 = 0x0000_EA4F | (type << 20)):
//   LSR.W: 0x0010_EA4F
//   ASR.W: 0x0020_EA4F
//   ROR.W: 0x0030_EA4F
//
// imm5 in 1..=31 to skip the imm5=0 special cases:
//   LSR #0 = LSR #32 (zeroes out result, but value-of-imm5=0 is not what
//                     we'd test here — defer to a separate spec)
//   ASR #0 = ASR #32 (sign-fills, similar)
//   ROR #0 = RRX     (rotate-right-with-extend through C — separate)
//
// Operations:
//   LSR.W: Rd = Rm >> imm5            (logical, zero-fill)
//   ASR.W: Rd = (Rm as i32) >> imm5   (arithmetic, sign-fill)
//   ROR.W: Rd = Rm.rotate_right(imm5)
//
// S=0 → no flag updates.

const SHIFT_W_IMM_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
    OperandField {
        name: "imm5",
        bits: &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ],
    },
];

const SHIFT_W_IMM_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 1, max: 31 },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_shift_w_imm(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rm = ops[1] as u8;
    state.reg.write_reg(rm, ops[3] as u32);
}

fn prop_lsr_w_imm_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let expected = pre.reg.read_reg(rm) >> imm5;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("LSR.W imm Rd != Rm >> imm5"))
    }
}

fn prop_asr_w_imm_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let expected = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ASR.W imm Rd != (Rm as i32) >> imm5"))
    }
}

fn prop_ror_w_imm_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let expected = pre.reg.read_reg(rm).rotate_right(imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ROR.W imm Rd != ROR(Rm, imm5)"))
    }
}

fn prop_shift_w_imm_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "shift.W imm must not modify Rm (Rd != Rm)",
        ))
    }
}

const LSR_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rm >> imm5",
        check: PropertyCheck::Custom(prop_lsr_w_imm_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_shift_w_imm_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ASR_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == (Rm as i32) >> imm5",
        check: PropertyCheck::Custom(prop_asr_w_imm_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_shift_w_imm_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ROR_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == ROR(Rm, imm5)",
        check: PropertyCheck::Custom(prop_ror_w_imm_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_shift_w_imm_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LSR_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "LSR.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-immediate)",
    encoding: Encoding {
        base: 0x0010_EA4F,
        width: 4,
        operand_fields: SHIFT_W_IMM_FIELDS,
    },
    operands: SHIFT_W_IMM_OPERANDS,
    setup: setup_shift_w_imm,
    execute: execute_thumb16,
    properties: LSR_W_IMM_PROPERTIES,
};

pub const ASR_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "ASR.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-immediate)",
    encoding: Encoding {
        base: 0x0020_EA4F,
        width: 4,
        operand_fields: SHIFT_W_IMM_FIELDS,
    },
    operands: SHIFT_W_IMM_OPERANDS,
    setup: setup_shift_w_imm,
    execute: execute_thumb16,
    properties: ASR_W_IMM_PROPERTIES,
};

pub const ROR_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "ROR.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-immediate)",
    encoding: Encoding {
        base: 0x0030_EA4F,
        width: 4,
        operand_fields: SHIFT_W_IMM_FIELDS,
    },
    operands: SHIFT_W_IMM_OPERANDS,
    setup: setup_shift_w_imm,
    execute: execute_thumb16,
    properties: ROR_W_IMM_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 149 — LSLS/LSRS/ASRS/RORS.W Rd, Rm, #imm5 S=1 (4 specs)
// ---------------------------------------------------------------------------
//
// Flag-setting companions to Step 147-148. Same encoding with hw1 bit 4
// = 1 (S=1). NZ from result, C from shifter carry_out, V unchanged.
//
// Bases (u32 = 0x0000_EA5F | (type << 20)):
//   LSLS.W: 0x0000_EA5F  (type=00)
//   LSRS.W: 0x0010_EA5F  (type=01)
//   ASRS.W: 0x0020_EA5F  (type=10)
//   RORS.W: 0x0030_EA5F  (type=11)
//
// Operations (imm5 in 1..=31, S=1):
//   LSLS.W: Rd = Rm << imm5;   C = (Rm >> (32 - imm5)) & 1
//   LSRS.W: Rd = Rm >> imm5;   C = (Rm >> (imm5 - 1)) & 1
//   ASRS.W: Rd = (Rm as i32) >> imm5;  C = (Rm >> (imm5 - 1)) & 1
//   RORS.W: Rd = ROR(Rm, imm5);        C = (Rm >> (imm5 - 1)) & 1
//
// N = bit31(Rd), Z = (Rd == 0), V unchanged.

#[inline]
fn shifts_w_imm_compute(type_kind: u8, rm_val: u32, imm5: u32) -> (u32, bool) {
    match type_kind {
        0 => {
            // LSL
            let r = rm_val << imm5;
            let c = ((rm_val >> (32 - imm5)) & 1) != 0;
            (r, c)
        }
        1 => {
            // LSR
            let r = rm_val >> imm5;
            let c = ((rm_val >> (imm5 - 1)) & 1) != 0;
            (r, c)
        }
        2 => {
            // ASR
            let r = ((rm_val as i32) >> imm5) as u32;
            let c = ((rm_val >> (imm5 - 1)) & 1) != 0;
            (r, c)
        }
        3 => {
            // ROR
            let r = rm_val.rotate_right(imm5);
            let c = ((rm_val >> (imm5 - 1)) & 1) != 0;
            (r, c)
        }
        _ => (0, false),
    }
}

fn prop_shifts_w_imm_full(
    type_kind: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let (r, c) = shifts_w_imm_compute(type_kind, pre.reg.read_reg(rm), imm5);
    if post.reg.read_reg(rd) != r
        || post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

fn prop_lsls_w_imm(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_shifts_w_imm_full(
        0,
        "LSLS.W imm Rd/NZC != Rm<<imm5 / NZ / bit(32-imm5)",
        p,
        q,
        o,
    )
}
fn prop_lsrs_w_imm(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_shifts_w_imm_full(
        1,
        "LSRS.W imm Rd/NZC != Rm>>imm5 / NZ / bit(imm5-1)",
        p,
        q,
        o,
    )
}
fn prop_asrs_w_imm(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_shifts_w_imm_full(
        2,
        "ASRS.W imm Rd/NZC != (i32)Rm>>imm5 / NZ / bit(imm5-1)",
        p,
        q,
        o,
    )
}
fn prop_rors_w_imm(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_shifts_w_imm_full(
        3,
        "RORS.W imm Rd/NZC != ROR(Rm,imm5) / NZ / bit(imm5-1)",
        p,
        q,
        o,
    )
}

fn prop_shifts_w_imm_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new(
            "shifts S-form imm must not modify Rm (Rd != Rm)",
        ))
    }
}

const LSLS_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZC == (Rm<<imm5, NZ(result), bit(32-imm5))",
        check: PropertyCheck::Custom(prop_lsls_w_imm),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_shifts_w_imm_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const LSRS_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZC == (Rm>>imm5, NZ(result), bit(imm5-1))",
        check: PropertyCheck::Custom(prop_lsrs_w_imm),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_shifts_w_imm_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ASRS_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZC == ((i32)Rm>>imm5, NZ(result), bit(imm5-1))",
        check: PropertyCheck::Custom(prop_asrs_w_imm),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_shifts_w_imm_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const RORS_W_IMM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd, NZC == (ROR(Rm,imm5), NZ(result), bit(imm5-1))",
        check: PropertyCheck::Custom(prop_rors_w_imm),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_shifts_w_imm_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const LSLS_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "LSLS.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-imm, S=1)",
    encoding: Encoding {
        base: 0x0000_EA5F,
        width: 4,
        operand_fields: SHIFT_W_IMM_FIELDS,
    },
    operands: SHIFT_W_IMM_OPERANDS,
    setup: setup_shift_w_imm,
    execute: execute_thumb16,
    properties: LSLS_W_IMM_PROPERTIES,
};

pub const LSRS_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "LSRS.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-imm, S=1)",
    encoding: Encoding {
        base: 0x0010_EA5F,
        width: 4,
        operand_fields: SHIFT_W_IMM_FIELDS,
    },
    operands: SHIFT_W_IMM_OPERANDS,
    setup: setup_shift_w_imm,
    execute: execute_thumb16,
    properties: LSRS_W_IMM_PROPERTIES,
};

pub const ASRS_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "ASRS.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-imm, S=1)",
    encoding: Encoding {
        base: 0x0020_EA5F,
        width: 4,
        operand_fields: SHIFT_W_IMM_FIELDS,
    },
    operands: SHIFT_W_IMM_OPERANDS,
    setup: setup_shift_w_imm,
    execute: execute_thumb16,
    properties: ASRS_W_IMM_PROPERTIES,
};

pub const RORS_W_IMM: InstructionSpec<CpuState> = InstructionSpec {
    name: "RORS.W Rd, Rm, #imm5 (Thumb-32, T2 shift-by-imm, S=1)",
    encoding: Encoding {
        base: 0x0030_EA5F,
        width: 4,
        operand_fields: SHIFT_W_IMM_FIELDS,
    },
    operands: SHIFT_W_IMM_OPERANDS,
    setup: setup_shift_w_imm,
    execute: execute_thumb16,
    properties: RORS_W_IMM_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 150 — ADD.W Rd, Rn, Rm, LSL #imm5 shifted-register (1 spec)
// ---------------------------------------------------------------------------
//
// Companion to ADD_W (LSL #0, Step covering plain register form). Same
// DataProcReg op4=1000 encoding with non-zero LSL shift applied to Rm.
//
// Encoding (T3, S=0, type=00 LSL):
//   hw1 = 1110 1011 0000 Rn
//   hw2 = 0 imm3 Rd imm2 00 Rm
//
// In u32 (hw2 << 16) | hw1:
//   - Rn   at [3:0]
//   - Rm   at [19:16]
//   - imm5 split across [30:28] (imm3) and [23:22] (imm2)
//   - type at [21:20] = 00 (LSL, baked into base)
//   - Rd   at [27:24]
//
// Base: u32 = 0x0000_EB00.
//
// Operation: Rd = Rn + (Rm << imm5)
// imm5 in 1..=31 (imm5=0 is the no-shift form covered by ADD_W).
// S=0 → no flag updates.

const ADD_W_LSL_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
    OperandField {
        name: "imm5",
        bits: &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ],
    },
];

const ADD_W_LSL_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 1, max: 31 },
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

fn setup_add_w_lsl(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // write_reg (not direct r[] indexing): the domain includes LR (r14),
    // which lives outside the r[0..=12] array.
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[4] as u32);
    state.reg.write_reg(rm, ops[5] as u32);
}

fn prop_add_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_add(pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADD.W LSL Rd != Rn + (Rm << imm5) (wrapping)",
        ))
    }
}

fn prop_add_w_lsl_rn_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    if rn != rd && post.reg.read_reg(rn) != pre.reg.read_reg(rn) {
        return Err(PropFailure::new("ADD.W LSL must not modify Rn (Rd != Rn)"));
    }
    if rm != rd && post.reg.read_reg(rm) != pre.reg.read_reg(rm) {
        return Err(PropFailure::new("ADD.W LSL must not modify Rm (Rd != Rm)"));
    }
    Ok(())
}

const ADD_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + (Rm << imm5)",
        check: PropertyCheck::Custom(prop_add_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADD_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T3 shifted register)",
    encoding: Encoding {
        base: 0x0000_EB00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ADD_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 151 — SUB.W / AND.W with LSL #imm5 shifted register (2 specs)
// ---------------------------------------------------------------------------
//
// Companions to ADD_W_LSL (Step 150). Same DataProcReg shape with
// op4 selecting the operation:
//
//   op4 = 1101 (SUB):  base 0x0000_EBA0
//   op4 = 0000 (AND):  base 0x0000_EA00
//
// Operations (S=0, imm5 in 1..=31):
//   SUB.W: Rd = Rn - (Rm << imm5)  (wrapping)
//   AND.W: Rd = Rn & (Rm << imm5)
//
// Same operand layout / setup as ADD_W_LSL.

fn prop_sub_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_sub(pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUB.W LSL Rd != Rn - (Rm << imm5) (wrapping)",
        ))
    }
}

fn prop_and_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) & (pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AND.W LSL Rd != Rn & (Rm << imm5)"))
    }
}

const SUB_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - (Rm << imm5)",
        check: PropertyCheck::Custom(prop_sub_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const AND_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & (Rm << imm5)",
        check: PropertyCheck::Custom(prop_and_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const SUB_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T3 shifted register)",
    encoding: Encoding {
        base: 0x0000_EBA0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: SUB_W_LSL_PROPERTIES,
};

pub const AND_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "AND.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T3 shifted register)",
    encoding: Encoding {
        base: 0x0000_EA00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: AND_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 152 — ORR.W / EOR.W / BIC.W with LSL #imm5 (3 specs)
// ---------------------------------------------------------------------------
//
// Companions to ADD/SUB/AND.W LSL (Steps 150-151). Same DataProcReg
// shape with op4 selecting the operation:
//
//   op4 = 0010 (ORR):  base 0x0000_EA40
//   op4 = 0100 (EOR):  base 0x0000_EA80
//   op4 = 0001 (BIC):  base 0x0000_EA20
//
// Operations (S=0, imm5 in 1..=31):
//   ORR.W: Rd = Rn | (Rm << imm5)
//   EOR.W: Rd = Rn ^ (Rm << imm5)
//   BIC.W: Rd = Rn & !(Rm << imm5)

fn prop_orr_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) | (pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORR.W LSL Rd != Rn | (Rm << imm5)"))
    }
}

fn prop_eor_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) ^ (pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EOR.W LSL Rd != Rn ^ (Rm << imm5)"))
    }
}

fn prop_bic_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) & !(pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BIC.W LSL Rd != Rn & !(Rm << imm5)"))
    }
}

const ORR_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | (Rm << imm5)",
        check: PropertyCheck::Custom(prop_orr_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EOR_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn ^ (Rm << imm5)",
        check: PropertyCheck::Custom(prop_eor_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const BIC_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & !(Rm << imm5)",
        check: PropertyCheck::Custom(prop_bic_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ORR_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORR.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted register)",
    encoding: Encoding {
        base: 0x0000_EA40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORR_W_LSL_PROPERTIES,
};

pub const EOR_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "EOR.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted register)",
    encoding: Encoding {
        base: 0x0000_EA80,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: EOR_W_LSL_PROPERTIES,
};

pub const BIC_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "BIC.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted register)",
    encoding: Encoding {
        base: 0x0000_EA20,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: BIC_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 153 — ADC/SBC/RSB.W with LSL #imm5 (3 specs)
// ---------------------------------------------------------------------------
//
// Carry-aware companions to Step 150-152. Same DataProcReg shape with
// op4 selecting the operation:
//
//   op4 = 1010 (ADC):  base 0x0000_EB40
//   op4 = 1011 (SBC):  base 0x0000_EB60
//   op4 = 1110 (RSB):  base 0x0000_EBC0
//
// Operations (S=0, imm5 in 1..=31):
//   ADC.W: Rd = AddWithCarry(Rn, Rm << imm5, pre.C)
//   SBC.W: Rd = AddWithCarry(Rn, !(Rm << imm5), pre.C)
//   RSB.W: Rd = (Rm << imm5) - Rn  (= AddWithCarry(!Rn, Rm << imm5, true))
//
// Operands include init_C for ADC/SBC (RSB ignores it; carry_in is
// fixed true).

const ADC_SBC_RSB_W_LSL_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 1, max: 31 },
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
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_adc_sbc_rsb_w_lsl(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    state.reg.write_reg(rn, ops[4] as u32);
    state.reg.write_reg(rm, ops[5] as u32);
    state.reg.apsr.c = ops[6] != 0;
}

fn prop_adc_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W LSL Rd != AddWithCarry(Rn, Rm<<imm5, pre.C)",
        ))
    }
}

fn prop_sbc_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBC.W LSL Rd != AddWithCarry(Rn, !(Rm<<imm5), pre.C)",
        ))
    }
}

fn prop_rsb_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let expected = shifted.wrapping_sub(pre.reg.read_reg(rn));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("RSB.W LSL Rd != (Rm << imm5) - Rn"))
    }
}

const ADC_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, Rm << imm5, pre.C)",
        check: PropertyCheck::Custom(prop_adc_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SBC_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == AddWithCarry(Rn, !(Rm << imm5), pre.C)",
        check: PropertyCheck::Custom(prop_sbc_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const RSB_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == (Rm << imm5) - Rn (wrapping)",
        check: PropertyCheck::Custom(prop_rsb_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADC_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADC.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T1 shifted register)",
    encoding: Encoding {
        base: 0x0000_EB40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: ADC_W_LSL_PROPERTIES,
};

pub const SBC_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBC.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted register)",
    encoding: Encoding {
        base: 0x0000_EB60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: SBC_W_LSL_PROPERTIES,
};

pub const RSB_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSB.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T1 shifted register)",
    encoding: Encoding {
        base: 0x0000_EBC0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: RSB_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 154 — MVN.W / ORN.W with LSL #imm5 (2 specs)
// ---------------------------------------------------------------------------
//
// Companions to AND/ORR/EOR/BIC.W LSL (Step 151-152). Same DataProcReg
// shape with op4 = 0011 selecting MVN (Rn=15) or ORN (Rn variable).
// Note: MOV.W with non-zero LSL imm5 is just LSL.W (already covered by
// LSL_W_IMM at Step 147), so we skip it here.
//
// Bases:
//   MVN.W: 0x0000_EA6F (op4=0011, Rn=15 baked)
//   ORN.W: 0x0000_EA60 (op4=0011, Rn variable)
//
// Operations (S=0, imm5 in 1..=31):
//   MVN.W: Rd = !(Rm << imm5)
//   ORN.W: Rd = Rn | !(Rm << imm5)

// ===== MVN.W LSL (Rn=15 baked, only Rd/Rm/imm5 are operands) =====

const MVN_W_LSL_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 24, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
    OperandField {
        name: "imm5",
        bits: &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ],
    },
];

const MVN_W_LSL_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 1, max: 31 },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_mvn_w_lsl(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rm = ops[1] as u8;
    state.reg.write_reg(rm, ops[3] as u32);
}

fn prop_mvn_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let expected = !(pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MVN.W LSL Rd != !(Rm << imm5)"))
    }
}

fn prop_mvn_w_lsl_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    if rd == rm {
        return Ok(());
    }
    if post.reg.read_reg(rm) == pre.reg.read_reg(rm) {
        Ok(())
    } else {
        Err(PropFailure::new("MVN.W LSL must not modify Rm (Rd != Rm)"))
    }
}

const MVN_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == !(Rm << imm5)",
        check: PropertyCheck::Custom(prop_mvn_w_lsl_result),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_mvn_w_lsl_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MVN_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVN.W Rd, Rm, LSL #imm5 (Thumb-32, T1 shifted register)",
    encoding: Encoding {
        base: 0x0000_EA6F,
        width: 4,
        operand_fields: MVN_W_LSL_FIELDS,
    },
    operands: MVN_W_LSL_OPERANDS,
    setup: setup_mvn_w_lsl,
    execute: execute_thumb16,
    properties: MVN_W_LSL_PROPERTIES,
};

// ===== ORN.W LSL (Rn variable) =====

fn prop_orn_w_lsl_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) | !(pre.reg.read_reg(rm) << imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORN.W LSL Rd != Rn | !(Rm << imm5)"))
    }
}

const ORN_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | !(Rm << imm5)",
        check: PropertyCheck::Custom(prop_orn_w_lsl_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ORN_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORN.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted register)",
    encoding: Encoding {
        base: 0x0000_EA60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORN_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 155 — CMP.W / CMN.W with LSL #imm5 (2 specs)
// ---------------------------------------------------------------------------
//
// Flag-only compare companions to ADD/SUB.W LSL (Step 150-151). Same
// DataProcReg shape with S=1 and Rd=15 baked, dispatching the result
// to APSR rather than a register.
//
// Bases (S=1, Rd=15 in hw2[11:8] = 1111 → u32[27:24] = 0xF):
//   CMP.W (op4=1101): 0x0F00_EBB0
//   CMN.W (op4=1000): 0x0F00_EB10
//
// Operations (imm5 in 1..=31):
//   CMP.W: NZCV = AddWithCarry(Rn, !(Rm << imm5), true)
//   CMN.W: NZCV = AddWithCarry(Rn, Rm << imm5, false)

const CMP_CMN_W_LSL_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
    OperandField {
        name: "imm5",
        bits: &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ],
    },
];

const CMP_CMN_W_LSL_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "Rm",
        kind: T32_REG_NO_SP,
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 1, max: 31 },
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

fn setup_cmp_cmn_w_lsl(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    state.reg.write_reg(rn, ops[3] as u32);
    state.reg.write_reg(rm, ops[4] as u32);
}

fn prop_cmp_w_lsl_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, true);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMP.W LSL NZCV != AddWithCarry(Rn, !(Rm<<imm5), true)",
        ));
    }
    Ok(())
}

fn prop_cmn_w_lsl_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, false);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMN.W LSL NZCV != AddWithCarry(Rn, Rm<<imm5, false)",
        ));
    }
    Ok(())
}

const CMP_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZCV == AddWithCarry(Rn, !(Rm << imm5), true)",
        check: PropertyCheck::Custom(prop_cmp_w_lsl_nzcv),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const CMN_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZCV == AddWithCarry(Rn, Rm << imm5, false)",
        check: PropertyCheck::Custom(prop_cmn_w_lsl_nzcv),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const CMP_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP.W Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted register)",
    encoding: Encoding {
        base: 0x0F00_EBB0,
        width: 4,
        operand_fields: CMP_CMN_W_LSL_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMP_W_LSL_PROPERTIES,
};

pub const CMN_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN.W Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted register)",
    encoding: Encoding {
        base: 0x0F00_EB10,
        width: 4,
        operand_fields: CMP_CMN_W_LSL_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMN_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 156 — TST.W / TEQ.W with LSL #imm5 (2 specs)
// ---------------------------------------------------------------------------
//
// Flag-only logical compare companions to AND/EOR.W LSL (Steps 151-152).
// Same DataProcReg shape with S=1 and Rd=15 baked.
//
// Bases (S=1, Rd=15 in u32[27:24] = 0xF):
//   TST.W (op4=0000): 0x0F00_EA10
//   TEQ.W (op4=0100): 0x0F00_EA90
//
// Operations (imm5 in 1..=31, type=LSL):
//   TST.W: result = Rn & (Rm << imm5)
//   TEQ.W: result = Rn ^ (Rm << imm5)
//
// Flag updates:
//   N = bit31(result), Z = (result == 0)
//   C = (Rm >> (32 - imm5)) & 1   (LSL shifter carry_out)
//   V unchanged

fn prop_tst_w_lsl_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let result = pre.reg.read_reg(rn) & shifted;
    let exp_c = ((pre.reg.read_reg(rm) >> (32 - imm5)) & 1) != 0;
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(
            "TST.W LSL NZC != bit31/==0/(Rm>>(32-imm5))",
        ));
    }
    Ok(())
}

fn prop_teq_w_lsl_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let result = pre.reg.read_reg(rn) ^ shifted;
    let exp_c = ((pre.reg.read_reg(rm) >> (32 - imm5)) & 1) != 0;
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(
            "TEQ.W LSL NZC != bit31/==0/(Rm>>(32-imm5))",
        ));
    }
    Ok(())
}

const TST_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZC == (bit31(Rn & (Rm<<imm5)), result==0, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_tst_w_lsl_full),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const TEQ_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "NZC == (bit31(Rn ^ (Rm<<imm5)), result==0, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_teq_w_lsl_full),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rm unchanged (flag-only op)",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const TST_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST.W Rn, Rm, LSL #imm5 (Thumb-32, T1 shifted register)",
    encoding: Encoding {
        base: 0x0F00_EA10,
        width: 4,
        operand_fields: CMP_CMN_W_LSL_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TST_W_LSL_PROPERTIES,
};

pub const TEQ_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "TEQ.W Rn, Rm, LSL #imm5 (Thumb-32, T1 shifted register)",
    encoding: Encoding {
        base: 0x0F00_EA90,
        width: 4,
        operand_fields: CMP_CMN_W_LSL_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TEQ_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 157 — ADDS.W / SUBS.W with LSL #imm5 (2 specs)
// ---------------------------------------------------------------------------
//
// S=1 (flag-updating) companions to ADD/SUB.W LSL (Step 150-151). Same
// DataProcReg shape with hw1 bit 4 = 1.
//
// Bases (S=1):
//   ADDS.W: 0x0000_EB10 (op4=1000; CMN when Rd=15, framework restricts Rd to 0..=12)
//   SUBS.W: 0x0000_EBB0 (op4=1101; CMP when Rd=15)
//
// Operations (imm5 in 1..=31):
//   ADDS.W: (Rd, NZCV) = AddWithCarry(Rn, Rm << imm5, false)
//   SUBS.W: (Rd, NZCV) = AddWithCarry(Rn, !(Rm << imm5), true)

fn prop_adds_w_lsl_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, false);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.read_reg(rd) != r
        || post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "ADDS.W LSL Rd/NZCV != AddWithCarry(Rn, Rm<<imm5, false)",
        ));
    }
    Ok(())
}

fn prop_subs_w_lsl_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, true);
    let exp_n = (r >> 31) != 0;
    let exp_z = r == 0;
    if post.reg.read_reg(rd) != r
        || post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "SUBS.W LSL Rd/NZCV != AddWithCarry(Rn, !(Rm<<imm5), true)",
        ));
    }
    Ok(())
}

const ADDS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZCV == AddWithCarry(Rn, Rm << imm5, false)",
        check: PropertyCheck::Custom(prop_adds_w_lsl_full),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUBS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZCV == AddWithCarry(Rn, !(Rm << imm5), true)",
        check: PropertyCheck::Custom(prop_subs_w_lsl_full),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADDS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T3 shifted register, S=1)",
    encoding: Encoding {
        base: 0x0000_EB10,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ADDS_W_LSL_PROPERTIES,
};

pub const SUBS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T3 shifted register, S=1)",
    encoding: Encoding {
        base: 0x0000_EBB0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: SUBS_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 158 — ANDS/ORRS/EORS/BICS.W with LSL #imm5 (4 specs)
// ---------------------------------------------------------------------------
//
// S=1 logic family with LSL #imm5 shift applied to Rm. Same DataProcReg
// shape as Step 152 (S=0 logic LSL) with hw1 bit 4 = 1.
//
// Bases (S=1):
//   ANDS.W: 0x0000_EA10 (op4=0000)
//   ORRS.W: 0x0000_EA50 (op4=0010)
//   EORS.W: 0x0000_EA90 (op4=0100)
//   BICS.W: 0x0000_EA30 (op4=0001)
//
// Operations (imm5 in 1..=31):
//   ANDS: result = Rn & (Rm << imm5)
//   ORRS: result = Rn | (Rm << imm5)
//   EORS: result = Rn ^ (Rm << imm5)
//   BICS: result = Rn & !(Rm << imm5)
//
// Flag updates:
//   N = bit31(result), Z = (result == 0)
//   C = (Rm >> (32 - imm5)) & 1   (LSL shifter carry_out)
//   V unchanged

#[inline]
fn logic_w_lsl_s1_compute(op_kind: u8, rn_val: u32, shifted: u32) -> u32 {
    match op_kind {
        0 => rn_val & shifted,
        1 => rn_val | shifted,
        2 => rn_val ^ shifted,
        3 => rn_val & !shifted,
        _ => 0,
    }
}

fn prop_logic_w_lsl_s1_full(
    op_kind: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let result = logic_w_lsl_s1_compute(op_kind, pre.reg.read_reg(rn), shifted);
    let exp_c = ((pre.reg.read_reg(rm) >> (32 - imm5)) & 1) != 0;
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

fn prop_ands_w_lsl(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_w_lsl_s1_full(
        0,
        "ANDS.W LSL Rd/NZC != Rn&(Rm<<imm5) / NZ / Rm[32-imm5]",
        p,
        q,
        o,
    )
}
fn prop_orrs_w_lsl(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_w_lsl_s1_full(
        1,
        "ORRS.W LSL Rd/NZC != Rn|(Rm<<imm5) / NZ / Rm[32-imm5]",
        p,
        q,
        o,
    )
}
fn prop_eors_w_lsl(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_w_lsl_s1_full(
        2,
        "EORS.W LSL Rd/NZC != Rn^(Rm<<imm5) / NZ / Rm[32-imm5]",
        p,
        q,
        o,
    )
}
fn prop_bics_w_lsl(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_logic_w_lsl_s1_full(
        3,
        "BICS.W LSL Rd/NZC != Rn&!(Rm<<imm5) / NZ / Rm[32-imm5]",
        p,
        q,
        o,
    )
}

const ANDS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn & (Rm<<imm5), NZ, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_ands_w_lsl),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORRS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn | (Rm<<imm5), NZ, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_orrs_w_lsl),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EORS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn ^ (Rm<<imm5), NZ, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_eors_w_lsl),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const BICS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn & !(Rm<<imm5), NZ, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_bics_w_lsl),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ANDS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ANDS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EA10,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ANDS_W_LSL_PROPERTIES,
};

pub const ORRS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORRS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EA50,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORRS_W_LSL_PROPERTIES,
};

pub const EORS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "EORS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EA90,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: EORS_W_LSL_PROPERTIES,
};

pub const BICS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "BICS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EA30,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: BICS_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 159 — ADCS/SBCS/RSBS.W with LSL #imm5 (3 specs)
// ---------------------------------------------------------------------------
//
// S=1 carry-aware arithmetic family with LSL #imm5 shift applied to Rm.
// Same DataProcReg shape as Step 153 (S=0) with hw1 bit 4 = 1.
//
// Bases (S=1):
//   ADCS.W: 0x0000_EB50 (op4=1010)
//   SBCS.W: 0x0000_EB70 (op4=1011)
//   RSBS.W: 0x0000_EBD0 (op4=1110)
//
// Operations (imm5 in 1..=31):
//   ADCS.W: (Rd, NZCV) = AddWithCarry(Rn, Rm << imm5, pre.C)
//   SBCS.W: (Rd, NZCV) = AddWithCarry(Rn, !(Rm << imm5), pre.C)
//   RSBS.W: (Rd, NZCV) = AddWithCarry(!Rn, Rm << imm5, true)

#[inline]
fn arith_s1_w_lsl_compute(op_kind: u8, rn_val: u32, shifted: u32, cin: bool) -> (u32, bool, bool) {
    match op_kind {
        0 => add_with_carry_u32(rn_val, shifted, cin),  // ADCS
        1 => add_with_carry_u32(rn_val, !shifted, cin), // SBCS
        2 => add_with_carry_u32(!rn_val, shifted, true), // RSBS
        _ => (0, false, false),
    }
}

fn prop_arith_s1_w_lsl_full(
    op_kind: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let (r, c, v) = arith_s1_w_lsl_compute(op_kind, pre.reg.read_reg(rn), shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) != r
        || post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

fn prop_adcs_w_lsl(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s1_w_lsl_full(
        0,
        "ADCS.W LSL Rd/NZCV != AddWithCarry(Rn, Rm<<imm5, pre.C)",
        p,
        q,
        o,
    )
}
fn prop_sbcs_w_lsl(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s1_w_lsl_full(
        1,
        "SBCS.W LSL Rd/NZCV != AddWithCarry(Rn, !(Rm<<imm5), pre.C)",
        p,
        q,
        o,
    )
}
fn prop_rsbs_w_lsl(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
    prop_arith_s1_w_lsl_full(
        2,
        "RSBS.W LSL Rd/NZCV != AddWithCarry(!Rn, Rm<<imm5, true)",
        p,
        q,
        o,
    )
}

const ADCS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZCV == AddWithCarry(Rn, Rm << imm5, pre.C)",
        check: PropertyCheck::Custom(prop_adcs_w_lsl),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SBCS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZCV == AddWithCarry(Rn, !(Rm << imm5), pre.C)",
        check: PropertyCheck::Custom(prop_sbcs_w_lsl),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const RSBS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZCV == AddWithCarry(!Rn, Rm << imm5, true)",
        check: PropertyCheck::Custom(prop_rsbs_w_lsl),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADCS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADCS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T1 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EB50,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: ADCS_W_LSL_PROPERTIES,
};

pub const SBCS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBCS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EB70,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: SBCS_W_LSL_PROPERTIES,
};

pub const RSBS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSBS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T1 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EBD0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: RSBS_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 160 — MVNS.W / ORNS.W with LSL #imm5 (2 specs)
// ---------------------------------------------------------------------------
//
// S=1 companions to MVN/ORN.W LSL (Step 154). MOVS.W with non-zero LSL
// imm5 is just LSLS.W (already covered by LSLS_W_IMM at Step 149).
//
// Bases (S=1):
//   MVNS.W: 0x0000_EA7F (op4=0011, Rn=15 baked)
//   ORNS.W: 0x0000_EA70 (op4=0011, Rn variable)
//
// Operations (imm5 in 1..=31):
//   MVNS.W: result = !(Rm << imm5)
//   ORNS.W: result = Rn | !(Rm << imm5)
//
// Flag updates:
//   N = bit31(result), Z = (result == 0)
//   C = (Rm >> (32 - imm5)) & 1   (LSL shifter carry_out)
//   V unchanged

fn prop_mvns_w_lsl_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let result = !shifted;
    let exp_c = ((pre.reg.read_reg(rm) >> (32 - imm5)) & 1) != 0;
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(
            "MVNS.W LSL Rd/NZC != !(Rm<<imm5) / NZ / Rm[32-imm5]",
        ));
    }
    Ok(())
}

fn prop_orns_w_lsl_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) << imm5;
    let result = pre.reg.read_reg(rn) | !shifted;
    let exp_c = ((pre.reg.read_reg(rm) >> (32 - imm5)) & 1) != 0;
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(
            "ORNS.W LSL Rd/NZC != Rn|!(Rm<<imm5) / NZ / Rm[32-imm5]",
        ));
    }
    Ok(())
}

const MVNS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (!(Rm<<imm5), NZ, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_mvns_w_lsl_full),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rm unchanged (unless Rd == Rm)",
        check: PropertyCheck::Custom(prop_mvn_w_lsl_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORNS_W_LSL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd/NZC == (Rn|!(Rm<<imm5), NZ, Rm[32-imm5])",
        check: PropertyCheck::Custom(prop_orns_w_lsl_full),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_V),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MVNS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVNS.W Rd, Rm, LSL #imm5 (Thumb-32, T1 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EA7F,
        width: 4,
        operand_fields: MVN_W_LSL_FIELDS,
    },
    operands: MVN_W_LSL_OPERANDS,
    setup: setup_mvn_w_lsl,
    execute: execute_thumb16,
    properties: MVNS_W_LSL_PROPERTIES,
};

pub const ORNS_W_LSL: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORNS.W Rd, Rn, Rm, LSL #imm5 (Thumb-32, T2 shifted, S=1)",
    encoding: Encoding {
        base: 0x0000_EA70,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORNS_W_LSL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 161 — ADD.W with LSR/ASR/ROR #imm5 shifts (3 specs)
// ---------------------------------------------------------------------------
//
// Companions to ADD_W_LSL (Step 150) covering the remaining shift types
// at u32[21:20]:
//
//   type=00 LSL (Step 150)
//   type=01 LSR  → base 0x0010_EB00
//   type=10 ASR  → base 0x0020_EB00
//   type=11 ROR  → base 0x0030_EB00
//
// Operations (S=0, imm5 in 1..=31):
//   ADD.W LSR: Rd = Rn + (Rm >> imm5)
//   ADD.W ASR: Rd = Rn + (((Rm as i32) >> imm5) as u32)
//   ADD.W ROR: Rd = Rn + ROR(Rm, imm5)

fn prop_add_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_add(pre.reg.read_reg(rm) >> imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADD.W LSR Rd != Rn + (Rm >> imm5) (wrapping)",
        ))
    }
}

fn prop_add_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let asr_val = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let expected = pre.reg.read_reg(rn).wrapping_add(asr_val);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADD.W ASR Rd != Rn + ((Rm as i32) >> imm5) (wrapping)",
        ))
    }
}

fn prop_add_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_add(pre.reg.read_reg(rm).rotate_right(imm5));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADD.W ROR Rd != Rn + ROR(Rm, imm5) (wrapping)",
        ))
    }
}

const ADD_W_LSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + (Rm >> imm5)",
        check: PropertyCheck::Custom(prop_add_w_lsr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ADD_W_ASR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + ((Rm as i32) >> imm5)",
        check: PropertyCheck::Custom(prop_add_w_asr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ADD_W_ROR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn + ROR(Rm, imm5)",
        check: PropertyCheck::Custom(prop_add_w_ror_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ADD_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T3 shifted)",
    encoding: Encoding {
        base: 0x0010_EB00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ADD_W_LSR_PROPERTIES,
};

pub const ADD_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T3 shifted)",
    encoding: Encoding {
        base: 0x0020_EB00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ADD_W_ASR_PROPERTIES,
};

pub const ADD_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T3 shifted)",
    encoding: Encoding {
        base: 0x0030_EB00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ADD_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 162 — SUB.W with LSR/ASR/ROR #imm5 shifts (3 specs)
// ---------------------------------------------------------------------------
//
// Companions to ADD.W LSR/ASR/ROR (Step 161). Same DataProcReg shape
// with op4 = 1101 (SUB).
//
// Bases:
//   SUB.W LSR: 0x0010_EBA0
//   SUB.W ASR: 0x0020_EBA0
//   SUB.W ROR: 0x0030_EBA0
//
// Operations (S=0, imm5 in 1..=31):
//   SUB.W LSR: Rd = Rn - (Rm >> imm5)
//   SUB.W ASR: Rd = Rn - (((Rm as i32) >> imm5) as u32)
//   SUB.W ROR: Rd = Rn - ROR(Rm, imm5)

fn prop_sub_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_sub(pre.reg.read_reg(rm) >> imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUB.W LSR Rd != Rn - (Rm >> imm5) (wrapping)",
        ))
    }
}

fn prop_sub_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let asr_val = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let expected = pre.reg.read_reg(rn).wrapping_sub(asr_val);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUB.W ASR Rd != Rn - ((Rm as i32) >> imm5) (wrapping)",
        ))
    }
}

fn prop_sub_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre
        .reg
        .read_reg(rn)
        .wrapping_sub(pre.reg.read_reg(rm).rotate_right(imm5));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUB.W ROR Rd != Rn - ROR(Rm, imm5) (wrapping)",
        ))
    }
}

const SUB_W_LSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - (Rm >> imm5)",
        check: PropertyCheck::Custom(prop_sub_w_lsr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUB_W_ASR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - ((Rm as i32) >> imm5)",
        check: PropertyCheck::Custom(prop_sub_w_asr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const SUB_W_ROR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn - ROR(Rm, imm5)",
        check: PropertyCheck::Custom(prop_sub_w_ror_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const SUB_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T3 shifted)",
    encoding: Encoding {
        base: 0x0010_EBA0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: SUB_W_LSR_PROPERTIES,
};

pub const SUB_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T3 shifted)",
    encoding: Encoding {
        base: 0x0020_EBA0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: SUB_W_ASR_PROPERTIES,
};

pub const SUB_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T3 shifted)",
    encoding: Encoding {
        base: 0x0030_EBA0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: SUB_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 163 — AND.W with LSR/ASR/ROR #imm5 shifts (3 specs)
// ---------------------------------------------------------------------------
//
// Companions to AND_W_LSL (Step 151). Same DataProcReg shape with
// op4 = 0000 (AND).
//
// Bases:
//   AND.W LSR: 0x0010_EA00
//   AND.W ASR: 0x0020_EA00
//   AND.W ROR: 0x0030_EA00
//
// Operations (S=0, imm5 in 1..=31):
//   AND.W LSR: Rd = Rn & (Rm >> imm5)
//   AND.W ASR: Rd = Rn & (((Rm as i32) >> imm5) as u32)
//   AND.W ROR: Rd = Rn & ROR(Rm, imm5)

fn prop_and_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) & (pre.reg.read_reg(rm) >> imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AND.W LSR Rd != Rn & (Rm >> imm5)"))
    }
}

fn prop_and_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let asr_val = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let expected = pre.reg.read_reg(rn) & asr_val;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AND.W ASR Rd != Rn & ((Rm as i32) >> imm5)",
        ))
    }
}

fn prop_and_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) & pre.reg.read_reg(rm).rotate_right(imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("AND.W ROR Rd != Rn & ROR(Rm, imm5)"))
    }
}

const AND_W_LSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & (Rm >> imm5)",
        check: PropertyCheck::Custom(prop_and_w_lsr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const AND_W_ASR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & ((Rm as i32) >> imm5)",
        check: PropertyCheck::Custom(prop_and_w_asr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const AND_W_ROR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & ROR(Rm, imm5)",
        check: PropertyCheck::Custom(prop_and_w_ror_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const AND_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "AND.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0010_EA00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: AND_W_LSR_PROPERTIES,
};

pub const AND_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "AND.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0020_EA00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: AND_W_ASR_PROPERTIES,
};

pub const AND_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "AND.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0030_EA00,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: AND_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 164 — ORR.W with LSR/ASR/ROR #imm5 shifts (3 specs)
// ---------------------------------------------------------------------------
//
// Companions to ORR_W_LSL (Step 152). Same DataProcReg shape with
// op4 = 0010 (ORR).
//
// Bases:
//   ORR.W LSR: 0x0010_EA40
//   ORR.W ASR: 0x0020_EA40
//   ORR.W ROR: 0x0030_EA40
//
// Operations (S=0, imm5 in 1..=31):
//   ORR.W LSR: Rd = Rn | (Rm >> imm5)
//   ORR.W ASR: Rd = Rn | (((Rm as i32) >> imm5) as u32)
//   ORR.W ROR: Rd = Rn | ROR(Rm, imm5)

fn prop_orr_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) | (pre.reg.read_reg(rm) >> imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORR.W LSR Rd != Rn | (Rm >> imm5)"))
    }
}

fn prop_orr_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let asr_val = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let expected = pre.reg.read_reg(rn) | asr_val;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORR.W ASR Rd != Rn | ((Rm as i32) >> imm5)",
        ))
    }
}

fn prop_orr_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) | pre.reg.read_reg(rm).rotate_right(imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORR.W ROR Rd != Rn | ROR(Rm, imm5)"))
    }
}

const ORR_W_LSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | (Rm >> imm5)",
        check: PropertyCheck::Custom(prop_orr_w_lsr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORR_W_ASR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | ((Rm as i32) >> imm5)",
        check: PropertyCheck::Custom(prop_orr_w_asr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const ORR_W_ROR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn | ROR(Rm, imm5)",
        check: PropertyCheck::Custom(prop_orr_w_ror_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const ORR_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORR.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0010_EA40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORR_W_LSR_PROPERTIES,
};

pub const ORR_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORR.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0020_EA40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORR_W_ASR_PROPERTIES,
};

pub const ORR_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORR.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0030_EA40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORR_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 165 — EOR.W / BIC.W with LSR/ASR/ROR #imm5 (6 specs)
// ---------------------------------------------------------------------------
//
// Companions to EOR/BIC.W LSL (Step 152). Same DataProcReg shape with
// op4 = 0100 (EOR) or op4 = 0001 (BIC).
//
// Bases:
//   EOR.W LSR: 0x0010_EA80   BIC.W LSR: 0x0010_EA20
//   EOR.W ASR: 0x0020_EA80   BIC.W ASR: 0x0020_EA20
//   EOR.W ROR: 0x0030_EA80   BIC.W ROR: 0x0030_EA20
//
// Operations (S=0, imm5 in 1..=31): result = Rn op shift(Rm, imm5)

#[inline]
fn eor_bic_w_shift_value(shift_type: u8, rm_val: u32, imm5: u32) -> u32 {
    match shift_type {
        0 => rm_val << imm5,                   // LSL (not used here)
        1 => rm_val >> imm5,                   // LSR
        2 => ((rm_val as i32) >> imm5) as u32, // ASR
        3 => rm_val.rotate_right(imm5),        // ROR
        _ => 0,
    }
}

fn prop_eor_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) ^ eor_bic_w_shift_value(1, pre.reg.read_reg(rm), imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EOR.W LSR Rd != Rn ^ (Rm >> imm5)"))
    }
}

fn prop_eor_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) ^ eor_bic_w_shift_value(2, pre.reg.read_reg(rm), imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "EOR.W ASR Rd != Rn ^ ((Rm as i32) >> imm5)",
        ))
    }
}

fn prop_eor_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) ^ eor_bic_w_shift_value(3, pre.reg.read_reg(rm), imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("EOR.W ROR Rd != Rn ^ ROR(Rm, imm5)"))
    }
}

fn prop_bic_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) & !eor_bic_w_shift_value(1, pre.reg.read_reg(rm), imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BIC.W LSR Rd != Rn & !(Rm >> imm5)"))
    }
}

fn prop_bic_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) & !eor_bic_w_shift_value(2, pre.reg.read_reg(rm), imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "BIC.W ASR Rd != Rn & !((Rm as i32) >> imm5)",
        ))
    }
}

fn prop_bic_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) & !eor_bic_w_shift_value(3, pre.reg.read_reg(rm), imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("BIC.W ROR Rd != Rn & !ROR(Rm, imm5)"))
    }
}

const EOR_W_LSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn ^ (Rm >> imm5)",
        check: PropertyCheck::Custom(prop_eor_w_lsr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EOR_W_ASR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn ^ ((Rm as i32) >> imm5)",
        check: PropertyCheck::Custom(prop_eor_w_asr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const EOR_W_ROR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn ^ ROR(Rm, imm5)",
        check: PropertyCheck::Custom(prop_eor_w_ror_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const BIC_W_LSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & !(Rm >> imm5)",
        check: PropertyCheck::Custom(prop_bic_w_lsr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const BIC_W_ASR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & !((Rm as i32) >> imm5)",
        check: PropertyCheck::Custom(prop_bic_w_asr_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

const BIC_W_ROR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Rn & !ROR(Rm, imm5)",
        check: PropertyCheck::Custom(prop_bic_w_ror_result),
    },
    Property {
        name: "Rn / Rm unchanged (unless aliased to Rd)",
        check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_N),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const EOR_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "EOR.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0010_EA80,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: EOR_W_LSR_PROPERTIES,
};

pub const EOR_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "EOR.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0020_EA80,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: EOR_W_ASR_PROPERTIES,
};

pub const EOR_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "EOR.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0030_EA80,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: EOR_W_ROR_PROPERTIES,
};

pub const BIC_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "BIC.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0010_EA20,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: BIC_W_LSR_PROPERTIES,
};

pub const BIC_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "BIC.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0020_EA20,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: BIC_W_ASR_PROPERTIES,
};

pub const BIC_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "BIC.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0030_EA20,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: BIC_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 166 — ADC/SBC/RSB.W with LSR/ASR/ROR #imm5 (9 specs)
// ---------------------------------------------------------------------------
//
// Companions to ADC/SBC/RSB.W LSL (Step 153). Same DataProcReg shape
// with op4 selecting the operation and shift type at u32[21:20].
//
// Bases:
//   ADC.W LSR/ASR/ROR: 0x0010_EB40 / 0x0020_EB40 / 0x0030_EB40
//   SBC.W LSR/ASR/ROR: 0x0010_EB60 / 0x0020_EB60 / 0x0030_EB60
//   RSB.W LSR/ASR/ROR: 0x0010_EBC0 / 0x0020_EBC0 / 0x0030_EBC0
//
// Operations (S=0, imm5 in 1..=31):
//   ADC.W: Rd = AddWithCarry(Rn, shift(Rm, imm5), pre.C)
//   SBC.W: Rd = AddWithCarry(Rn, !shift(Rm, imm5), pre.C)
//   RSB.W: Rd = shift(Rm, imm5) - Rn (= AddWithCarry(!Rn, shift, true))

fn prop_adc_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) >> imm5;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W LSR Rd != AddWithCarry(Rn, Rm>>imm5, pre.C)",
        ))
    }
}

fn prop_adc_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W ASR Rd != AddWithCarry(Rn, ASR(Rm,imm5), pre.C)",
        ))
    }
}

fn prop_adc_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm).rotate_right(imm5);
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADC.W ROR Rd != AddWithCarry(Rn, ROR(Rm,imm5), pre.C)",
        ))
    }
}

fn prop_sbc_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) >> imm5;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBC.W LSR Rd != AddWithCarry(Rn, !(Rm>>imm5), pre.C)",
        ))
    }
}

fn prop_sbc_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBC.W ASR Rd != AddWithCarry(Rn, !ASR(Rm,imm5), pre.C)",
        ))
    }
}

fn prop_sbc_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm).rotate_right(imm5);
    let (expected, _, _) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBC.W ROR Rd != AddWithCarry(Rn, !ROR(Rm,imm5), pre.C)",
        ))
    }
}

fn prop_rsb_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm) >> imm5;
    let expected = shifted.wrapping_sub(pre.reg.read_reg(rn));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("RSB.W LSR Rd != (Rm >> imm5) - Rn"))
    }
}

fn prop_rsb_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let expected = shifted.wrapping_sub(pre.reg.read_reg(rn));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "RSB.W ASR Rd != ((Rm as i32) >> imm5) - Rn",
        ))
    }
}

fn prop_rsb_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = pre.reg.read_reg(rm).rotate_right(imm5);
    let expected = shifted.wrapping_sub(pre.reg.read_reg(rn));
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("RSB.W ROR Rd != ROR(Rm, imm5) - Rn"))
    }
}

macro_rules! adc_sbc_rsb_w_shift_props {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
            },
            Property {
                name: "Rn / Rm unchanged (unless aliased to Rd)",
                check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
            },
            Property {
                name: "N unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_N),
            },
            Property {
                name: "Z unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
                name: "PC advances by 4",
                check: PropertyCheck::PcAdvanceBytes(4),
            },
        ];
    };
}

adc_sbc_rsb_w_shift_props!(
    ADC_W_LSR_PROPERTIES,
    "Rd == AddWithCarry(Rn, Rm >> imm5, pre.C)",
    prop_adc_w_lsr_result
);
adc_sbc_rsb_w_shift_props!(
    ADC_W_ASR_PROPERTIES,
    "Rd == AddWithCarry(Rn, ASR(Rm,imm5), pre.C)",
    prop_adc_w_asr_result
);
adc_sbc_rsb_w_shift_props!(
    ADC_W_ROR_PROPERTIES,
    "Rd == AddWithCarry(Rn, ROR(Rm,imm5), pre.C)",
    prop_adc_w_ror_result
);
adc_sbc_rsb_w_shift_props!(
    SBC_W_LSR_PROPERTIES,
    "Rd == AddWithCarry(Rn, !(Rm >> imm5), pre.C)",
    prop_sbc_w_lsr_result
);
adc_sbc_rsb_w_shift_props!(
    SBC_W_ASR_PROPERTIES,
    "Rd == AddWithCarry(Rn, !ASR(Rm,imm5), pre.C)",
    prop_sbc_w_asr_result
);
adc_sbc_rsb_w_shift_props!(
    SBC_W_ROR_PROPERTIES,
    "Rd == AddWithCarry(Rn, !ROR(Rm,imm5), pre.C)",
    prop_sbc_w_ror_result
);
adc_sbc_rsb_w_shift_props!(
    RSB_W_LSR_PROPERTIES,
    "Rd == (Rm >> imm5) - Rn (wrapping)",
    prop_rsb_w_lsr_result
);
adc_sbc_rsb_w_shift_props!(
    RSB_W_ASR_PROPERTIES,
    "Rd == ASR(Rm, imm5) - Rn (wrapping)",
    prop_rsb_w_asr_result
);
adc_sbc_rsb_w_shift_props!(
    RSB_W_ROR_PROPERTIES,
    "Rd == ROR(Rm, imm5) - Rn (wrapping)",
    prop_rsb_w_ror_result
);

pub const ADC_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADC.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0010_EB40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: ADC_W_LSR_PROPERTIES,
};

pub const ADC_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADC.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0020_EB40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: ADC_W_ASR_PROPERTIES,
};

pub const ADC_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADC.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0030_EB40,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: ADC_W_ROR_PROPERTIES,
};

pub const SBC_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBC.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0010_EB60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: SBC_W_LSR_PROPERTIES,
};

pub const SBC_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBC.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0020_EB60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: SBC_W_ASR_PROPERTIES,
};

pub const SBC_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "SBC.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0030_EB60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: SBC_W_ROR_PROPERTIES,
};

pub const RSB_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSB.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0010_EBC0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: RSB_W_LSR_PROPERTIES,
};

pub const RSB_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSB.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0020_EBC0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: RSB_W_ASR_PROPERTIES,
};

pub const RSB_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "RSB.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0030_EBC0,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADC_SBC_RSB_W_LSL_OPERANDS,
    setup: setup_adc_sbc_rsb_w_lsl,
    execute: execute_thumb16,
    properties: RSB_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 167 — MVN.W / ORN.W with LSR/ASR/ROR #imm5 (6 specs)
// ---------------------------------------------------------------------------
//
// Companions to MVN/ORN.W LSL (Step 154). Same DataProcReg shape with
// op4 = 0011, shift type at u32[21:20].
//
// Bases:
//   MVN.W LSR/ASR/ROR: 0x0010_EA6F / 0x0020_EA6F / 0x0030_EA6F (Rn=15 baked)
//   ORN.W LSR/ASR/ROR: 0x0010_EA60 / 0x0020_EA60 / 0x0030_EA60 (Rn variable)
//
// Operations (S=0, imm5 in 1..=31):
//   MVN.W: Rd = !shift(Rm, imm5)
//   ORN.W: Rd = Rn | !shift(Rm, imm5)

fn prop_mvn_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let expected = !(pre.reg.read_reg(rm) >> imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MVN.W LSR Rd != !(Rm >> imm5)"))
    }
}

fn prop_mvn_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let asr_val = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let expected = !asr_val;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MVN.W ASR Rd != !((Rm as i32) >> imm5)"))
    }
}

fn prop_mvn_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let expected = !pre.reg.read_reg(rm).rotate_right(imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MVN.W ROR Rd != !ROR(Rm, imm5)"))
    }
}

fn prop_orn_w_lsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) | !(pre.reg.read_reg(rm) >> imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORN.W LSR Rd != Rn | !(Rm >> imm5)"))
    }
}

fn prop_orn_w_asr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let asr_val = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let expected = pre.reg.read_reg(rn) | !asr_val;
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ORN.W ASR Rd != Rn | !((Rm as i32) >> imm5)",
        ))
    }
}

fn prop_orn_w_ror_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let expected = pre.reg.read_reg(rn) | !pre.reg.read_reg(rm).rotate_right(imm5);
    if post.reg.read_reg(rd) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORN.W ROR Rd != Rn | !ROR(Rm, imm5)"))
    }
}

macro_rules! mvn_w_shift_props {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
            },
            Property {
                name: "Rm unchanged (unless Rd == Rm)",
                check: PropertyCheck::Custom(prop_mvn_w_lsl_rm_unchanged_unless_aliased),
            },
            Property {
                name: "N unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_N),
            },
            Property {
                name: "Z unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
                name: "PC advances by 4",
                check: PropertyCheck::PcAdvanceBytes(4),
            },
        ];
    };
}

macro_rules! orn_w_shift_props {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
            },
            Property {
                name: "Rn / Rm unchanged (unless aliased to Rd)",
                check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
            },
            Property {
                name: "N unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_N),
            },
            Property {
                name: "Z unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_Z),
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
                name: "PC advances by 4",
                check: PropertyCheck::PcAdvanceBytes(4),
            },
        ];
    };
}

mvn_w_shift_props!(
    MVN_W_LSR_PROPERTIES,
    "Rd == !(Rm >> imm5)",
    prop_mvn_w_lsr_result
);
mvn_w_shift_props!(
    MVN_W_ASR_PROPERTIES,
    "Rd == !((Rm as i32) >> imm5)",
    prop_mvn_w_asr_result
);
mvn_w_shift_props!(
    MVN_W_ROR_PROPERTIES,
    "Rd == !ROR(Rm, imm5)",
    prop_mvn_w_ror_result
);
orn_w_shift_props!(
    ORN_W_LSR_PROPERTIES,
    "Rd == Rn | !(Rm >> imm5)",
    prop_orn_w_lsr_result
);
orn_w_shift_props!(
    ORN_W_ASR_PROPERTIES,
    "Rd == Rn | !((Rm as i32) >> imm5)",
    prop_orn_w_asr_result
);
orn_w_shift_props!(
    ORN_W_ROR_PROPERTIES,
    "Rd == Rn | !ROR(Rm, imm5)",
    prop_orn_w_ror_result
);

pub const MVN_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVN.W Rd, Rm, LSR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0010_EA6F,
        width: 4,
        operand_fields: MVN_W_LSL_FIELDS,
    },
    operands: MVN_W_LSL_OPERANDS,
    setup: setup_mvn_w_lsl,
    execute: execute_thumb16,
    properties: MVN_W_LSR_PROPERTIES,
};

pub const MVN_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVN.W Rd, Rm, ASR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0020_EA6F,
        width: 4,
        operand_fields: MVN_W_LSL_FIELDS,
    },
    operands: MVN_W_LSL_OPERANDS,
    setup: setup_mvn_w_lsl,
    execute: execute_thumb16,
    properties: MVN_W_ASR_PROPERTIES,
};

pub const MVN_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MVN.W Rd, Rm, ROR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0030_EA6F,
        width: 4,
        operand_fields: MVN_W_LSL_FIELDS,
    },
    operands: MVN_W_LSL_OPERANDS,
    setup: setup_mvn_w_lsl,
    execute: execute_thumb16,
    properties: MVN_W_ROR_PROPERTIES,
};

pub const ORN_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORN.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0010_EA60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORN_W_LSR_PROPERTIES,
};

pub const ORN_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORN.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0020_EA60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORN_W_ASR_PROPERTIES,
};

pub const ORN_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ORN.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0030_EA60,
        width: 4,
        operand_fields: ADD_W_LSL_FIELDS,
    },
    operands: ADD_W_LSL_OPERANDS,
    setup: setup_add_w_lsl,
    execute: execute_thumb16,
    properties: ORN_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 168 — CMP/CMN/TST/TEQ.W with LSR/ASR/ROR #imm5 (12 specs)
// ---------------------------------------------------------------------------
//
// Companions to Step 155-156 (LSL form). Same DataProcReg shape with
// shift type at u32[21:20], S=1, Rd=15 baked.
//
// Bases (Rd=15 in u32[27:24] = 0xF):
//   CMP.W LSR/ASR/ROR: 0x0F10_EBB0 / 0x0F20_EBB0 / 0x0F30_EBB0
//   CMN.W LSR/ASR/ROR: 0x0F10_EB10 / 0x0F20_EB10 / 0x0F30_EB10
//   TST.W LSR/ASR/ROR: 0x0F10_EA10 / 0x0F20_EA10 / 0x0F30_EA10
//   TEQ.W LSR/ASR/ROR: 0x0F10_EA90 / 0x0F20_EA90 / 0x0F30_EA90
//
// Operations:
//   CMP.W: NZCV = AddWithCarry(Rn, !shift(Rm, imm5), true)
//   CMN.W: NZCV = AddWithCarry(Rn, shift(Rm, imm5), false)
//   TST.W: result = Rn & shift(Rm, imm5);
//          C = shifter carry_out (Rm[imm5-1] for LSR/ASR/ROR)
//   TEQ.W: result = Rn ^ shift(Rm, imm5); C = same as TST

const COMPARE_W_LSR_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 0, width: 4 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 16, width: 4 }],
    },
    OperandField {
        name: "imm5",
        bits: &[
            BitRange { lsb: 28, width: 3 },
            BitRange { lsb: 22, width: 2 },
        ],
    },
];

// Same operand layout as CMP_CMN_W_LSL (Rn, Rm, imm5, init_Rn, init_Rm).

fn prop_cmp_w_lsr_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) >> imm5;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, true);
    if post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMP.W LSR NZCV != AddWithCarry(Rn, !(Rm>>imm5), true)",
        ));
    }
    Ok(())
}

fn prop_cmp_w_asr_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, true);
    if post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMP.W ASR NZCV != AddWithCarry(Rn, !ASR(Rm,imm5), true)",
        ));
    }
    Ok(())
}

fn prop_cmp_w_ror_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm).rotate_right(imm5);
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), !shifted, true);
    if post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMP.W ROR NZCV != AddWithCarry(Rn, !ROR(Rm,imm5), true)",
        ));
    }
    Ok(())
}

fn prop_cmn_w_lsr_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) >> imm5;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, false);
    if post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMN.W LSR NZCV != AddWithCarry(Rn, Rm>>imm5, false)",
        ));
    }
    Ok(())
}

fn prop_cmn_w_asr_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, false);
    if post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMN.W ASR NZCV != AddWithCarry(Rn, ASR(Rm,imm5), false)",
        ));
    }
    Ok(())
}

fn prop_cmn_w_ror_nzcv(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm).rotate_right(imm5);
    let (r, c, v) = add_with_carry_u32(pre.reg.read_reg(rn), shifted, false);
    if post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(
            "CMN.W ROR NZCV != AddWithCarry(Rn, ROR(Rm,imm5), false)",
        ));
    }
    Ok(())
}

#[inline]
fn tst_teq_w_other_shift_carry(shift_type: u8, rm_val: u32, imm5: u32) -> bool {
    // For LSR/ASR/ROR with imm5 in 1..=31, shifter carry_out = Rm[imm5-1].
    let _ = shift_type;
    ((rm_val >> (imm5 - 1)) & 1) != 0
}

fn prop_tst_w_lsr_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) >> imm5;
    let result = pre.reg.read_reg(rn) & shifted;
    let exp_c = tst_teq_w_other_shift_carry(1, pre.reg.read_reg(rm), imm5);
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new("TST.W LSR NZC != bit31/==0/Rm[imm5-1]"));
    }
    Ok(())
}

fn prop_tst_w_asr_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let result = pre.reg.read_reg(rn) & shifted;
    let exp_c = tst_teq_w_other_shift_carry(2, pre.reg.read_reg(rm), imm5);
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new("TST.W ASR NZC != bit31/==0/Rm[imm5-1]"));
    }
    Ok(())
}

fn prop_tst_w_ror_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm).rotate_right(imm5);
    let result = pre.reg.read_reg(rn) & shifted;
    let exp_c = tst_teq_w_other_shift_carry(3, pre.reg.read_reg(rm), imm5);
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new("TST.W ROR NZC != bit31/==0/Rm[imm5-1]"));
    }
    Ok(())
}

fn prop_teq_w_lsr_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm) >> imm5;
    let result = pre.reg.read_reg(rn) ^ shifted;
    let exp_c = tst_teq_w_other_shift_carry(1, pre.reg.read_reg(rm), imm5);
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new("TEQ.W LSR NZC != bit31/==0/Rm[imm5-1]"));
    }
    Ok(())
}

fn prop_teq_w_asr_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = ((pre.reg.read_reg(rm) as i32) >> imm5) as u32;
    let result = pre.reg.read_reg(rn) ^ shifted;
    let exp_c = tst_teq_w_other_shift_carry(2, pre.reg.read_reg(rm), imm5);
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new("TEQ.W ASR NZC != bit31/==0/Rm[imm5-1]"));
    }
    Ok(())
}

fn prop_teq_w_ror_full(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as u8;
    let rm = ops[1] as u8;
    let imm5 = ops[2] as u32;
    let shifted = pre.reg.read_reg(rm).rotate_right(imm5);
    let result = pre.reg.read_reg(rn) ^ shifted;
    let exp_c = tst_teq_w_other_shift_carry(3, pre.reg.read_reg(rm), imm5);
    if post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new("TEQ.W ROR NZC != bit31/==0/Rm[imm5-1]"));
    }
    Ok(())
}

macro_rules! cmp_cmn_w_shift_props {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
            },
            Property {
                name: "Rn unchanged (flag-only op)",
                check: PropertyCheck::RegUnchanged { reg_op: 0 },
            },
            Property {
                name: "Rm unchanged (flag-only op)",
                check: PropertyCheck::RegUnchanged { reg_op: 1 },
            },
            Property {
                name: "PC advances by 4",
                check: PropertyCheck::PcAdvanceBytes(4),
            },
        ];
    };
}

macro_rules! tst_teq_w_shift_props {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
            },
            Property {
                name: "V unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_V),
            },
            Property {
                name: "Rn unchanged (flag-only op)",
                check: PropertyCheck::RegUnchanged { reg_op: 0 },
            },
            Property {
                name: "Rm unchanged (flag-only op)",
                check: PropertyCheck::RegUnchanged { reg_op: 1 },
            },
            Property {
                name: "PC advances by 4",
                check: PropertyCheck::PcAdvanceBytes(4),
            },
        ];
    };
}

cmp_cmn_w_shift_props!(
    CMP_W_LSR_PROPERTIES,
    "NZCV == AddWithCarry(Rn, !(Rm >> imm5), true)",
    prop_cmp_w_lsr_nzcv
);
cmp_cmn_w_shift_props!(
    CMP_W_ASR_PROPERTIES,
    "NZCV == AddWithCarry(Rn, !ASR(Rm,imm5), true)",
    prop_cmp_w_asr_nzcv
);
cmp_cmn_w_shift_props!(
    CMP_W_ROR_PROPERTIES,
    "NZCV == AddWithCarry(Rn, !ROR(Rm,imm5), true)",
    prop_cmp_w_ror_nzcv
);
cmp_cmn_w_shift_props!(
    CMN_W_LSR_PROPERTIES,
    "NZCV == AddWithCarry(Rn, Rm >> imm5, false)",
    prop_cmn_w_lsr_nzcv
);
cmp_cmn_w_shift_props!(
    CMN_W_ASR_PROPERTIES,
    "NZCV == AddWithCarry(Rn, ASR(Rm,imm5), false)",
    prop_cmn_w_asr_nzcv
);
cmp_cmn_w_shift_props!(
    CMN_W_ROR_PROPERTIES,
    "NZCV == AddWithCarry(Rn, ROR(Rm,imm5), false)",
    prop_cmn_w_ror_nzcv
);
tst_teq_w_shift_props!(
    TST_W_LSR_PROPERTIES,
    "NZC == (bit31(Rn & (Rm>>imm5)), result==0, Rm[imm5-1])",
    prop_tst_w_lsr_full
);
tst_teq_w_shift_props!(
    TST_W_ASR_PROPERTIES,
    "NZC == (bit31(Rn & ASR(Rm,imm5)), result==0, Rm[imm5-1])",
    prop_tst_w_asr_full
);
tst_teq_w_shift_props!(
    TST_W_ROR_PROPERTIES,
    "NZC == (bit31(Rn & ROR(Rm,imm5)), result==0, Rm[imm5-1])",
    prop_tst_w_ror_full
);
tst_teq_w_shift_props!(
    TEQ_W_LSR_PROPERTIES,
    "NZC == (bit31(Rn ^ (Rm>>imm5)), result==0, Rm[imm5-1])",
    prop_teq_w_lsr_full
);
tst_teq_w_shift_props!(
    TEQ_W_ASR_PROPERTIES,
    "NZC == (bit31(Rn ^ ASR(Rm,imm5)), result==0, Rm[imm5-1])",
    prop_teq_w_asr_full
);
tst_teq_w_shift_props!(
    TEQ_W_ROR_PROPERTIES,
    "NZC == (bit31(Rn ^ ROR(Rm,imm5)), result==0, Rm[imm5-1])",
    prop_teq_w_ror_full
);

pub const CMP_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP.W Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0F10_EBB0,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMP_W_LSR_PROPERTIES,
};

pub const CMP_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP.W Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0F20_EBB0,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMP_W_ASR_PROPERTIES,
};

pub const CMP_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP.W Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0F30_EBB0,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMP_W_ROR_PROPERTIES,
};

pub const CMN_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN.W Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0F10_EB10,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMN_W_LSR_PROPERTIES,
};

pub const CMN_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN.W Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0F20_EB10,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMN_W_ASR_PROPERTIES,
};

pub const CMN_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMN.W Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted)",
    encoding: Encoding {
        base: 0x0F30_EB10,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: CMN_W_ROR_PROPERTIES,
};

pub const TST_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST.W Rn, Rm, LSR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0F10_EA10,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TST_W_LSR_PROPERTIES,
};

pub const TST_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST.W Rn, Rm, ASR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0F20_EA10,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TST_W_ASR_PROPERTIES,
};

pub const TST_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "TST.W Rn, Rm, ROR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0F30_EA10,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TST_W_ROR_PROPERTIES,
};

pub const TEQ_W_LSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "TEQ.W Rn, Rm, LSR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0F10_EA90,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TEQ_W_LSR_PROPERTIES,
};

pub const TEQ_W_ASR: InstructionSpec<CpuState> = InstructionSpec {
    name: "TEQ.W Rn, Rm, ASR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0F20_EA90,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TEQ_W_ASR_PROPERTIES,
};

pub const TEQ_W_ROR: InstructionSpec<CpuState> = InstructionSpec {
    name: "TEQ.W Rn, Rm, ROR #imm5 (Thumb-32, T1 shifted)",
    encoding: Encoding {
        base: 0x0F30_EA90,
        width: 4,
        operand_fields: COMPARE_W_LSR_FIELDS,
    },
    operands: CMP_CMN_W_LSL_OPERANDS,
    setup: setup_cmp_cmn_w_lsl,
    execute: execute_thumb16,
    properties: TEQ_W_ROR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 169 — ADDS/SUBS/ADCS/SBCS/RSBS.W with LSR/ASR/ROR (15 specs)
// ---------------------------------------------------------------------------
//
// S=1 companions to Steps 157 (ADDS/SUBS LSL) and 159 (ADCS/SBCS/RSBS LSL).
// Shift type at u32[21:20].
//
// Bases:
//   ADDS.W: 0x0010_EB10 / 0x0020_EB10 / 0x0030_EB10
//   SUBS.W: 0x0010_EBB0 / 0x0020_EBB0 / 0x0030_EBB0
//   ADCS.W: 0x0010_EB50 / 0x0020_EB50 / 0x0030_EB50
//   SBCS.W: 0x0010_EB70 / 0x0020_EB70 / 0x0030_EB70
//   RSBS.W: 0x0010_EBD0 / 0x0020_EBD0 / 0x0030_EBD0
//
// Operations (imm5 in 1..=31):
//   ADDS: AddWithCarry(Rn, shift(Rm, imm5), false)
//   SUBS: AddWithCarry(Rn, !shift(Rm, imm5), true)
//   ADCS: AddWithCarry(Rn, shift(Rm, imm5), pre.C)
//   SBCS: AddWithCarry(Rn, !shift(Rm, imm5), pre.C)
//   RSBS: AddWithCarry(!Rn, shift(Rm, imm5), true)

#[inline]
fn arith_s1_other_shift_value(shift_type: u8, rm_val: u32, imm5: u32) -> u32 {
    match shift_type {
        1 => rm_val >> imm5,
        2 => ((rm_val as i32) >> imm5) as u32,
        3 => rm_val.rotate_right(imm5),
        _ => rm_val << imm5,
    }
}

#[inline]
fn arith_s1_w_shift_kind(op_kind: u8, rn_val: u32, shifted: u32, cin: bool) -> (u32, bool, bool) {
    match op_kind {
        0 => add_with_carry_u32(rn_val, shifted, false), // ADDS
        1 => add_with_carry_u32(rn_val, !shifted, true), // SUBS
        2 => add_with_carry_u32(rn_val, shifted, cin),   // ADCS
        3 => add_with_carry_u32(rn_val, !shifted, cin),  // SBCS
        4 => add_with_carry_u32(!rn_val, shifted, true), // RSBS
        _ => (0, false, false),
    }
}

fn prop_arith_s1_w_shift_full(
    op_kind: u8,
    shift_type: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as u8;
    let rn = ops[1] as u8;
    let rm = ops[2] as u8;
    let imm5 = ops[3] as u32;
    let shifted = arith_s1_other_shift_value(shift_type, pre.reg.read_reg(rm), imm5);
    let (r, c, v) = arith_s1_w_shift_kind(op_kind, pre.reg.read_reg(rn), shifted, pre.reg.apsr.c);
    if post.reg.read_reg(rd) != r
        || post.reg.apsr.n != ((r >> 31) != 0)
        || post.reg.apsr.z != (r == 0)
        || post.reg.apsr.c != c
        || post.reg.apsr.v != v
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

macro_rules! arith_s1_shift_prop {
    ($name:ident, $op_kind:expr, $shift_type:expr, $msg:expr) => {
        fn $name(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
            prop_arith_s1_w_shift_full($op_kind, $shift_type, $msg, p, q, o)
        }
    };
}

arith_s1_shift_prop!(
    prop_adds_w_lsr,
    0,
    1,
    "ADDS.W LSR Rd/NZCV != AddWithCarry(Rn, Rm>>imm5, false)"
);
arith_s1_shift_prop!(
    prop_adds_w_asr,
    0,
    2,
    "ADDS.W ASR Rd/NZCV != AddWithCarry(Rn, ASR(Rm,imm5), false)"
);
arith_s1_shift_prop!(
    prop_adds_w_ror,
    0,
    3,
    "ADDS.W ROR Rd/NZCV != AddWithCarry(Rn, ROR(Rm,imm5), false)"
);
arith_s1_shift_prop!(
    prop_subs_w_lsr,
    1,
    1,
    "SUBS.W LSR Rd/NZCV != AddWithCarry(Rn, !(Rm>>imm5), true)"
);
arith_s1_shift_prop!(
    prop_subs_w_asr,
    1,
    2,
    "SUBS.W ASR Rd/NZCV != AddWithCarry(Rn, !ASR(Rm,imm5), true)"
);
arith_s1_shift_prop!(
    prop_subs_w_ror,
    1,
    3,
    "SUBS.W ROR Rd/NZCV != AddWithCarry(Rn, !ROR(Rm,imm5), true)"
);
arith_s1_shift_prop!(
    prop_adcs_w_lsr,
    2,
    1,
    "ADCS.W LSR Rd/NZCV != AddWithCarry(Rn, Rm>>imm5, pre.C)"
);
arith_s1_shift_prop!(
    prop_adcs_w_asr,
    2,
    2,
    "ADCS.W ASR Rd/NZCV != AddWithCarry(Rn, ASR(Rm,imm5), pre.C)"
);
arith_s1_shift_prop!(
    prop_adcs_w_ror,
    2,
    3,
    "ADCS.W ROR Rd/NZCV != AddWithCarry(Rn, ROR(Rm,imm5), pre.C)"
);
arith_s1_shift_prop!(
    prop_sbcs_w_lsr,
    3,
    1,
    "SBCS.W LSR Rd/NZCV != AddWithCarry(Rn, !(Rm>>imm5), pre.C)"
);
arith_s1_shift_prop!(
    prop_sbcs_w_asr,
    3,
    2,
    "SBCS.W ASR Rd/NZCV != AddWithCarry(Rn, !ASR(Rm,imm5), pre.C)"
);
arith_s1_shift_prop!(
    prop_sbcs_w_ror,
    3,
    3,
    "SBCS.W ROR Rd/NZCV != AddWithCarry(Rn, !ROR(Rm,imm5), pre.C)"
);
arith_s1_shift_prop!(
    prop_rsbs_w_lsr,
    4,
    1,
    "RSBS.W LSR Rd/NZCV != AddWithCarry(!Rn, Rm>>imm5, true)"
);
arith_s1_shift_prop!(
    prop_rsbs_w_asr,
    4,
    2,
    "RSBS.W ASR Rd/NZCV != AddWithCarry(!Rn, ASR(Rm,imm5), true)"
);
arith_s1_shift_prop!(
    prop_rsbs_w_ror,
    4,
    3,
    "RSBS.W ROR Rd/NZCV != AddWithCarry(!Rn, ROR(Rm,imm5), true)"
);

macro_rules! arith_s1_shift_props_set {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
            },
            Property {
                name: "Rn / Rm unchanged (unless aliased to Rd)",
                check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
            },
            Property {
                name: "PC advances by 4",
                check: PropertyCheck::PcAdvanceBytes(4),
            },
        ];
    };
}

arith_s1_shift_props_set!(
    ADDS_W_LSR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, Rm>>imm5, false)",
    prop_adds_w_lsr
);
arith_s1_shift_props_set!(
    ADDS_W_ASR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, ASR(Rm,imm5), false)",
    prop_adds_w_asr
);
arith_s1_shift_props_set!(
    ADDS_W_ROR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, ROR(Rm,imm5), false)",
    prop_adds_w_ror
);
arith_s1_shift_props_set!(
    SUBS_W_LSR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, !(Rm>>imm5), true)",
    prop_subs_w_lsr
);
arith_s1_shift_props_set!(
    SUBS_W_ASR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, !ASR(Rm,imm5), true)",
    prop_subs_w_asr
);
arith_s1_shift_props_set!(
    SUBS_W_ROR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, !ROR(Rm,imm5), true)",
    prop_subs_w_ror
);
arith_s1_shift_props_set!(
    ADCS_W_LSR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, Rm>>imm5, pre.C)",
    prop_adcs_w_lsr
);
arith_s1_shift_props_set!(
    ADCS_W_ASR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, ASR(Rm,imm5), pre.C)",
    prop_adcs_w_asr
);
arith_s1_shift_props_set!(
    ADCS_W_ROR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, ROR(Rm,imm5), pre.C)",
    prop_adcs_w_ror
);
arith_s1_shift_props_set!(
    SBCS_W_LSR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, !(Rm>>imm5), pre.C)",
    prop_sbcs_w_lsr
);
arith_s1_shift_props_set!(
    SBCS_W_ASR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, !ASR(Rm,imm5), pre.C)",
    prop_sbcs_w_asr
);
arith_s1_shift_props_set!(
    SBCS_W_ROR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(Rn, !ROR(Rm,imm5), pre.C)",
    prop_sbcs_w_ror
);
arith_s1_shift_props_set!(
    RSBS_W_LSR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(!Rn, Rm>>imm5, true)",
    prop_rsbs_w_lsr
);
arith_s1_shift_props_set!(
    RSBS_W_ASR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(!Rn, ASR(Rm,imm5), true)",
    prop_rsbs_w_asr
);
arith_s1_shift_props_set!(
    RSBS_W_ROR_PROPERTIES,
    "Rd/NZCV == AddWithCarry(!Rn, ROR(Rm,imm5), true)",
    prop_rsbs_w_ror
);

macro_rules! arith_s1_w_shift_spec {
    ($name:ident, $title:expr, $base:expr, $operands:ident, $setup:ident, $props:ident) => {
        pub const $name: InstructionSpec<CpuState> = InstructionSpec {
            name: $title,
            encoding: Encoding {
                base: $base,
                width: 4,
                operand_fields: ADD_W_LSL_FIELDS,
            },
            operands: $operands,
            setup: $setup,
            execute: execute_thumb16,
            properties: $props,
        };
    };
}

arith_s1_w_shift_spec!(
    ADDS_W_LSR,
    "ADDS.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T3 shifted, S=1)",
    0x0010_EB10,
    ADD_W_LSL_OPERANDS,
    setup_add_w_lsl,
    ADDS_W_LSR_PROPERTIES
);
arith_s1_w_shift_spec!(
    ADDS_W_ASR,
    "ADDS.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T3 shifted, S=1)",
    0x0020_EB10,
    ADD_W_LSL_OPERANDS,
    setup_add_w_lsl,
    ADDS_W_ASR_PROPERTIES
);
arith_s1_w_shift_spec!(
    ADDS_W_ROR,
    "ADDS.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T3 shifted, S=1)",
    0x0030_EB10,
    ADD_W_LSL_OPERANDS,
    setup_add_w_lsl,
    ADDS_W_ROR_PROPERTIES
);
arith_s1_w_shift_spec!(
    SUBS_W_LSR,
    "SUBS.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T3 shifted, S=1)",
    0x0010_EBB0,
    ADD_W_LSL_OPERANDS,
    setup_add_w_lsl,
    SUBS_W_LSR_PROPERTIES
);
arith_s1_w_shift_spec!(
    SUBS_W_ASR,
    "SUBS.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T3 shifted, S=1)",
    0x0020_EBB0,
    ADD_W_LSL_OPERANDS,
    setup_add_w_lsl,
    SUBS_W_ASR_PROPERTIES
);
arith_s1_w_shift_spec!(
    SUBS_W_ROR,
    "SUBS.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T3 shifted, S=1)",
    0x0030_EBB0,
    ADD_W_LSL_OPERANDS,
    setup_add_w_lsl,
    SUBS_W_ROR_PROPERTIES
);
arith_s1_w_shift_spec!(
    ADCS_W_LSR,
    "ADCS.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T1 shifted, S=1)",
    0x0010_EB50,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    ADCS_W_LSR_PROPERTIES
);
arith_s1_w_shift_spec!(
    ADCS_W_ASR,
    "ADCS.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T1 shifted, S=1)",
    0x0020_EB50,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    ADCS_W_ASR_PROPERTIES
);
arith_s1_w_shift_spec!(
    ADCS_W_ROR,
    "ADCS.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T1 shifted, S=1)",
    0x0030_EB50,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    ADCS_W_ROR_PROPERTIES
);
arith_s1_w_shift_spec!(
    SBCS_W_LSR,
    "SBCS.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T2 shifted, S=1)",
    0x0010_EB70,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    SBCS_W_LSR_PROPERTIES
);
arith_s1_w_shift_spec!(
    SBCS_W_ASR,
    "SBCS.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T2 shifted, S=1)",
    0x0020_EB70,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    SBCS_W_ASR_PROPERTIES
);
arith_s1_w_shift_spec!(
    SBCS_W_ROR,
    "SBCS.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T2 shifted, S=1)",
    0x0030_EB70,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    SBCS_W_ROR_PROPERTIES
);
arith_s1_w_shift_spec!(
    RSBS_W_LSR,
    "RSBS.W Rd, Rn, Rm, LSR #imm5 (Thumb-32, T1 shifted, S=1)",
    0x0010_EBD0,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    RSBS_W_LSR_PROPERTIES
);
arith_s1_w_shift_spec!(
    RSBS_W_ASR,
    "RSBS.W Rd, Rn, Rm, ASR #imm5 (Thumb-32, T1 shifted, S=1)",
    0x0020_EBD0,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    RSBS_W_ASR_PROPERTIES
);
arith_s1_w_shift_spec!(
    RSBS_W_ROR,
    "RSBS.W Rd, Rn, Rm, ROR #imm5 (Thumb-32, T1 shifted, S=1)",
    0x0030_EBD0,
    ADC_SBC_RSB_W_LSL_OPERANDS,
    setup_adc_sbc_rsb_w_lsl,
    RSBS_W_ROR_PROPERTIES
);
// ---------------------------------------------------------------------------
// Phase S-2 Step 170 — S=1 logic family with LSR/ASR/ROR (18 specs)
// ---------------------------------------------------------------------------
//
// Companions to Step 158 (ANDS/ORRS/EORS/BICS LSL) and 160 (MVNS/ORNS LSL).
// Shift type at u32[21:20]. For non-LSL shifts in S=1 logic ops:
//   C = Rm[imm5-1] (shifter carry_out for LSR/ASR/ROR with imm5 in 1..=31)
//
// Bases (S=1):
//   ANDS.W LSR/ASR/ROR: 0x0010_EA10 / 0x0020_EA10 / 0x0030_EA10
//   ORRS.W LSR/ASR/ROR: 0x0010_EA50 / 0x0020_EA50 / 0x0030_EA50
//   EORS.W LSR/ASR/ROR: 0x0010_EA90 / 0x0020_EA90 / 0x0030_EA90
//   BICS.W LSR/ASR/ROR: 0x0010_EA30 / 0x0020_EA30 / 0x0030_EA30
//   MVNS.W LSR/ASR/ROR: 0x0010_EA7F / 0x0020_EA7F / 0x0030_EA7F (Rn=15)
//   ORNS.W LSR/ASR/ROR: 0x0010_EA70 / 0x0020_EA70 / 0x0030_EA70

#[inline]
fn logic_s1_other_shift_value(shift_type: u8, rm_val: u32, imm5: u32) -> u32 {
    match shift_type {
        1 => rm_val >> imm5,
        2 => ((rm_val as i32) >> imm5) as u32,
        3 => rm_val.rotate_right(imm5),
        _ => rm_val << imm5,
    }
}

#[inline]
fn logic_s1_other_shift_carry(rm_val: u32, imm5: u32) -> bool {
    // For LSR/ASR/ROR with imm5 in 1..=31, shifter carry_out = Rm[imm5-1].
    ((rm_val >> (imm5 - 1)) & 1) != 0
}

#[inline]
fn logic_s1_w_compute(op_kind: u8, rn_val: u32, shifted: u32) -> u32 {
    match op_kind {
        0 => rn_val & shifted,  // ANDS
        1 => rn_val | shifted,  // ORRS
        2 => rn_val ^ shifted,  // EORS
        3 => rn_val & !shifted, // BICS
        4 => !shifted,          // MVNS (Rn ignored)
        5 => rn_val | !shifted, // ORNS
        _ => 0,
    }
}

fn prop_logic_s1_w_shift_full(
    op_kind: u8,
    shift_type: u8,
    name: &'static str,
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    // Op layout: ANDS/ORRS/EORS/BICS/ORNS use [Rd, Rn, Rm, imm5, init_Rn]
    // (ADD_W_LSL_OPERANDS); MVNS uses [Rd, Rm, imm5, init_Rm] (MVN_W_LSL_OPERANDS).
    let (rd, rm_idx, imm5_idx) = if op_kind == 4 {
        (ops[0] as u8, ops[1] as u8, 2)
    } else {
        (ops[0] as u8, ops[2] as u8, 3)
    };
    let rn_idx = if op_kind == 4 { 0u8 } else { ops[1] as u8 };
    let imm5 = ops[imm5_idx] as u32;
    let rn_val = if op_kind == 4 {
        0u32
    } else {
        pre.reg.read_reg(rn_idx)
    };
    let shifted = logic_s1_other_shift_value(shift_type, pre.reg.read_reg(rm_idx), imm5);
    let result = logic_s1_w_compute(op_kind, rn_val, shifted);
    let exp_c = logic_s1_other_shift_carry(pre.reg.read_reg(rm_idx), imm5);
    if post.reg.read_reg(rd) != result
        || post.reg.apsr.n != ((result >> 31) != 0)
        || post.reg.apsr.z != (result == 0)
        || post.reg.apsr.c != exp_c
    {
        return Err(PropFailure::new(name));
    }
    Ok(())
}

macro_rules! logic_s1_shift_prop {
    ($name:ident, $op:expr, $stype:expr, $msg:expr) => {
        fn $name(p: &CpuState, q: &CpuState, o: &[u64]) -> Result<(), PropFailure> {
            prop_logic_s1_w_shift_full($op, $stype, $msg, p, q, o)
        }
    };
}

logic_s1_shift_prop!(prop_ands_w_lsr, 0, 1, "ANDS.W LSR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_ands_w_asr, 0, 2, "ANDS.W ASR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_ands_w_ror, 0, 3, "ANDS.W ROR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_orrs_w_lsr, 1, 1, "ORRS.W LSR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_orrs_w_asr, 1, 2, "ORRS.W ASR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_orrs_w_ror, 1, 3, "ORRS.W ROR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_eors_w_lsr, 2, 1, "EORS.W LSR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_eors_w_asr, 2, 2, "EORS.W ASR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_eors_w_ror, 2, 3, "EORS.W ROR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_bics_w_lsr, 3, 1, "BICS.W LSR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_bics_w_asr, 3, 2, "BICS.W ASR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_bics_w_ror, 3, 3, "BICS.W ROR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_mvns_w_lsr, 4, 1, "MVNS.W LSR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_mvns_w_asr, 4, 2, "MVNS.W ASR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_mvns_w_ror, 4, 3, "MVNS.W ROR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_orns_w_lsr, 5, 1, "ORNS.W LSR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_orns_w_asr, 5, 2, "ORNS.W ASR Rd/NZC mismatch");
logic_s1_shift_prop!(prop_orns_w_ror, 5, 3, "ORNS.W ROR Rd/NZC mismatch");

macro_rules! logic_s1_shift_props_3op {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
            },
            Property {
                name: "V unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_V),
            },
            Property {
                name: "Rn / Rm unchanged (unless aliased to Rd)",
                check: PropertyCheck::Custom(prop_add_w_lsl_rn_rm_unchanged_unless_aliased),
            },
            Property {
                name: "PC advances by 4",
                check: PropertyCheck::PcAdvanceBytes(4),
            },
        ];
    };
}

macro_rules! logic_s1_shift_props_2op {
    ($name:ident, $title:expr, $check:ident) => {
        const $name: &[Property<CpuState>] = &[
            Property {
                name: $title,
                check: PropertyCheck::Custom($check),
            },
            Property {
                name: "V unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_V),
            },
            Property {
                name: "Rm unchanged (unless Rd == Rm)",
                check: PropertyCheck::Custom(prop_mvn_w_lsl_rm_unchanged_unless_aliased),
            },
            Property {
                name: "PC advances by 4",
                check: PropertyCheck::PcAdvanceBytes(4),
            },
        ];
    };
}

logic_s1_shift_props_3op!(
    ANDS_W_LSR_PROPERTIES,
    "Rd/NZC == (Rn & (Rm>>imm5), NZ, Rm[imm5-1])",
    prop_ands_w_lsr
);
logic_s1_shift_props_3op!(
    ANDS_W_ASR_PROPERTIES,
    "Rd/NZC == (Rn & ASR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_ands_w_asr
);
logic_s1_shift_props_3op!(
    ANDS_W_ROR_PROPERTIES,
    "Rd/NZC == (Rn & ROR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_ands_w_ror
);
logic_s1_shift_props_3op!(
    ORRS_W_LSR_PROPERTIES,
    "Rd/NZC == (Rn | (Rm>>imm5), NZ, Rm[imm5-1])",
    prop_orrs_w_lsr
);
logic_s1_shift_props_3op!(
    ORRS_W_ASR_PROPERTIES,
    "Rd/NZC == (Rn | ASR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_orrs_w_asr
);
logic_s1_shift_props_3op!(
    ORRS_W_ROR_PROPERTIES,
    "Rd/NZC == (Rn | ROR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_orrs_w_ror
);
logic_s1_shift_props_3op!(
    EORS_W_LSR_PROPERTIES,
    "Rd/NZC == (Rn ^ (Rm>>imm5), NZ, Rm[imm5-1])",
    prop_eors_w_lsr
);
logic_s1_shift_props_3op!(
    EORS_W_ASR_PROPERTIES,
    "Rd/NZC == (Rn ^ ASR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_eors_w_asr
);
logic_s1_shift_props_3op!(
    EORS_W_ROR_PROPERTIES,
    "Rd/NZC == (Rn ^ ROR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_eors_w_ror
);
logic_s1_shift_props_3op!(
    BICS_W_LSR_PROPERTIES,
    "Rd/NZC == (Rn & !(Rm>>imm5), NZ, Rm[imm5-1])",
    prop_bics_w_lsr
);
logic_s1_shift_props_3op!(
    BICS_W_ASR_PROPERTIES,
    "Rd/NZC == (Rn & !ASR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_bics_w_asr
);
logic_s1_shift_props_3op!(
    BICS_W_ROR_PROPERTIES,
    "Rd/NZC == (Rn & !ROR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_bics_w_ror
);
logic_s1_shift_props_2op!(
    MVNS_W_LSR_PROPERTIES,
    "Rd/NZC == (!(Rm>>imm5), NZ, Rm[imm5-1])",
    prop_mvns_w_lsr
);
logic_s1_shift_props_2op!(
    MVNS_W_ASR_PROPERTIES,
    "Rd/NZC == (!ASR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_mvns_w_asr
);
logic_s1_shift_props_2op!(
    MVNS_W_ROR_PROPERTIES,
    "Rd/NZC == (!ROR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_mvns_w_ror
);
logic_s1_shift_props_3op!(
    ORNS_W_LSR_PROPERTIES,
    "Rd/NZC == (Rn | !(Rm>>imm5), NZ, Rm[imm5-1])",
    prop_orns_w_lsr
);
logic_s1_shift_props_3op!(
    ORNS_W_ASR_PROPERTIES,
    "Rd/NZC == (Rn | !ASR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_orns_w_asr
);
logic_s1_shift_props_3op!(
    ORNS_W_ROR_PROPERTIES,
    "Rd/NZC == (Rn | !ROR(Rm,imm5), NZ, Rm[imm5-1])",
    prop_orns_w_ror
);

macro_rules! logic_s1_w_3op_spec {
    ($name:ident, $title:expr, $base:expr, $props:ident) => {
        pub const $name: InstructionSpec<CpuState> = InstructionSpec {
            name: $title,
            encoding: Encoding {
                base: $base,
                width: 4,
                operand_fields: ADD_W_LSL_FIELDS,
            },
            operands: ADD_W_LSL_OPERANDS,
            setup: setup_add_w_lsl,
            execute: execute_thumb16,
            properties: $props,
        };
    };
}

macro_rules! logic_s1_w_2op_spec {
    ($name:ident, $title:expr, $base:expr, $props:ident) => {
        pub const $name: InstructionSpec<CpuState> = InstructionSpec {
            name: $title,
            encoding: Encoding {
                base: $base,
                width: 4,
                operand_fields: MVN_W_LSL_FIELDS,
            },
            operands: MVN_W_LSL_OPERANDS,
            setup: setup_mvn_w_lsl,
            execute: execute_thumb16,
            properties: $props,
        };
    };
}

logic_s1_w_3op_spec!(
    ANDS_W_LSR,
    "ANDS.W LSR (Thumb-32, T2 shifted, S=1)",
    0x0010_EA10,
    ANDS_W_LSR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ANDS_W_ASR,
    "ANDS.W ASR (Thumb-32, T2 shifted, S=1)",
    0x0020_EA10,
    ANDS_W_ASR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ANDS_W_ROR,
    "ANDS.W ROR (Thumb-32, T2 shifted, S=1)",
    0x0030_EA10,
    ANDS_W_ROR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ORRS_W_LSR,
    "ORRS.W LSR (Thumb-32, T2 shifted, S=1)",
    0x0010_EA50,
    ORRS_W_LSR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ORRS_W_ASR,
    "ORRS.W ASR (Thumb-32, T2 shifted, S=1)",
    0x0020_EA50,
    ORRS_W_ASR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ORRS_W_ROR,
    "ORRS.W ROR (Thumb-32, T2 shifted, S=1)",
    0x0030_EA50,
    ORRS_W_ROR_PROPERTIES
);
logic_s1_w_3op_spec!(
    EORS_W_LSR,
    "EORS.W LSR (Thumb-32, T2 shifted, S=1)",
    0x0010_EA90,
    EORS_W_LSR_PROPERTIES
);
logic_s1_w_3op_spec!(
    EORS_W_ASR,
    "EORS.W ASR (Thumb-32, T2 shifted, S=1)",
    0x0020_EA90,
    EORS_W_ASR_PROPERTIES
);
logic_s1_w_3op_spec!(
    EORS_W_ROR,
    "EORS.W ROR (Thumb-32, T2 shifted, S=1)",
    0x0030_EA90,
    EORS_W_ROR_PROPERTIES
);
logic_s1_w_3op_spec!(
    BICS_W_LSR,
    "BICS.W LSR (Thumb-32, T2 shifted, S=1)",
    0x0010_EA30,
    BICS_W_LSR_PROPERTIES
);
logic_s1_w_3op_spec!(
    BICS_W_ASR,
    "BICS.W ASR (Thumb-32, T2 shifted, S=1)",
    0x0020_EA30,
    BICS_W_ASR_PROPERTIES
);
logic_s1_w_3op_spec!(
    BICS_W_ROR,
    "BICS.W ROR (Thumb-32, T2 shifted, S=1)",
    0x0030_EA30,
    BICS_W_ROR_PROPERTIES
);
logic_s1_w_2op_spec!(
    MVNS_W_LSR,
    "MVNS.W LSR (Thumb-32, T1 shifted, S=1)",
    0x0010_EA7F,
    MVNS_W_LSR_PROPERTIES
);
logic_s1_w_2op_spec!(
    MVNS_W_ASR,
    "MVNS.W ASR (Thumb-32, T1 shifted, S=1)",
    0x0020_EA7F,
    MVNS_W_ASR_PROPERTIES
);
logic_s1_w_2op_spec!(
    MVNS_W_ROR,
    "MVNS.W ROR (Thumb-32, T1 shifted, S=1)",
    0x0030_EA7F,
    MVNS_W_ROR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ORNS_W_LSR,
    "ORNS.W LSR (Thumb-32, T2 shifted, S=1)",
    0x0010_EA70,
    ORNS_W_LSR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ORNS_W_ASR,
    "ORNS.W ASR (Thumb-32, T2 shifted, S=1)",
    0x0020_EA70,
    ORNS_W_ASR_PROPERTIES
);
logic_s1_w_3op_spec!(
    ORNS_W_ROR,
    "ORNS.W ROR (Thumb-32, T2 shifted, S=1)",
    0x0030_EA70,
    ORNS_W_ROR_PROPERTIES
);
#[cfg(test)]
mod bl_fixture_tests {
    use super::bl_offset_from_encoded;

    /// Canonical `(encoded, expected_offset)` pairs derived by hand from
    /// ARMv8-M ARM A7.7.18 without going through the reference decoder's
    /// own sign-extension code. If the shared ARM ARM formula were
    /// misread, both the decoder and `bl_offset_from_encoded` would drift
    /// together; this table pins them to a ground truth that neither
    /// side computed.
    ///
    /// Each row's derivation is spelled out in the inline comment so a
    /// reviewer can audit it without re-running the formula.
    #[test]
    fn bl_offset_from_encoded_canonical_cases() {
        // Case 1: offset = 0 (branch to "next instruction" = pc + 4).
        //   imm25 = 0, so S=0 I1=0 I2=0 imm10=0 imm11=0.
        //   I1 = !(J1 ^ S) = 0  →  J1 = 1 (since S = 0, J1 XOR 0 must be 1).
        //   I2 = 0                →  J2 = 1.
        //   encoded = (S<<23) | (J1<<22) | (J2<<21) | (imm10<<11) | imm11
        //           = 0 | 0x400000 | 0x200000 | 0 | 0 = 0x600000
        assert_eq!(bl_offset_from_encoded(0x60_0000), 0);

        // Case 2: offset = +4 bytes.
        //   imm25 = 4 = bit 2 set  →  bit 1 of imm11 set (imm25 = imm11 << 1).
        //   S=0 I1=0 I2=0 imm10=0 imm11=0x002
        //   J1 = 1, J2 = 1 (same reasoning as Case 1)
        //   encoded = 0 | 0x400000 | 0x200000 | 0 | 0x002 = 0x600002
        assert_eq!(bl_offset_from_encoded(0x60_0002), 4);

        // Case 3: offset = -2 bytes (branch backward by one Thumb halfword).
        //   imm25 = -2 = 0x1FF_FFFE in 25-bit two's complement.
        //   S=1 I1=1 I2=1 imm10=0x3FF imm11=0x7FF
        //   J1 = !(1^1) ^ ... wait, J1 = !I1 XOR S = !1 XOR 1 = 0 XOR 1 = 1.
        //   J2 = 1 similarly.
        //   encoded = 0x800000 | 0x400000 | 0x200000 | (0x3FF<<11) | 0x7FF
        //           = 0x800000 | 0x400000 | 0x200000 | 0x1FF800 | 0x7FF
        //           = 0xFFFFFF
        assert_eq!(bl_offset_from_encoded(0xFF_FFFF), -2);

        // Case 4: offset = max positive = +16_777_214 (2^24 - 2).
        //   imm25 = 0x00_FFFFFE. Bit 24 = 0 (S=0), bits 23-22 = 11 (I1=I2=1),
        //   imm10 = 0x3FF, imm11 = 0x7FF, bit 0 = 0.
        //   J1 = !I1 XOR S = !1 XOR 0 = 0, J2 = 0.
        //   encoded = 0 | 0 | 0 | (0x3FF<<11) | 0x7FF = 0x1FFFFF
        assert_eq!(bl_offset_from_encoded(0x1F_FFFF), 16_777_214);

        // Case 5: offset = min negative = -16_777_216 (-2^24).
        //   imm25 = 0x0100_0000. Bit 24 = 1 (S=1), bits 23-22 = 00 (I1=I2=0),
        //   imm10 = 0, imm11 = 0, bit 0 = 0.
        //   J1 = !I1 XOR S = !0 XOR 1 = 1 XOR 1 = 0, J2 = 0.
        //   encoded = (1<<23) | 0 | 0 | 0 | 0 = 0x800000
        assert_eq!(bl_offset_from_encoded(0x80_0000), -16_777_216);
    }
}
