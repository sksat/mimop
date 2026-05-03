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
    Property, PropertyCheck,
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
