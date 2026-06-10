//! Thumb-16 shift-family specs.
//!
//! Phase S-2 Step 61 (register-form LSLS/LSRS/ASRS/RORS + CMP/MOVS imm8,
//! incl. the `rp2350_shift_spec!` macro) and Steps 75-76 (immediate-form
//! LSLS/LSRS/ASRS imm5 + RSBS/CMN). Shared helpers live in the parent
//! module (`use super::*`).

use super::*;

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

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB16_SHIFT_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    // Basic Thumb-16 specs (already defined in `isa_spec.rs`, just
    // missing from this list — closes ~34k decoder-only snapshot
    // words covering the M0+ inheritance baseline).
    match_entry(&LSLS_IMM5),
    match_entry(&LSRS_IMM5),
    match_entry(&ASRS_IMM5),
    match_entry(&LSLS),
    match_entry(&LSRS),
    match_entry(&ASRS),
    match_entry(&RORS),
    match_entry(&MOVS_IMM8),
    match_entry(&CMP_REG),
    match_entry(&CMN),
    match_entry(&RSBS),
];
