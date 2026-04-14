use super::*;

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
        check: PropertyCheck::Custom(prop_lsls_imm5_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_lsls_imm5_flag_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_lsls_imm5_flag_z),
    },
    Property {
        name: "C == shifter_carry(Rm, imm5) (preserved when imm5=0)",
        check: PropertyCheck::Custom(prop_lsls_imm5_flag_c),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::Custom(prop_v_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::Custom(prop_pc_advance_by_2),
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
        check: PropertyCheck::Custom(prop_lsrs_imm5_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_lsrs_imm5_flag_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_lsrs_imm5_flag_z),
    },
    Property {
        name: "C == shifter_carry",
        check: PropertyCheck::Custom(prop_lsrs_imm5_flag_c),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::Custom(prop_v_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::Custom(prop_pc_advance_by_2),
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
        check: PropertyCheck::Custom(prop_asrs_imm5_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_asrs_imm5_flag_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_asrs_imm5_flag_z),
    },
    Property {
        name: "C == shifter_carry",
        check: PropertyCheck::Custom(prop_asrs_imm5_flag_c),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::Custom(prop_v_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::Custom(prop_pc_advance_by_2),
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
        check: PropertyCheck::Custom(prop_adds_imm3_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_adds_imm3_flag_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_adds_imm3_flag_z),
    },
    Property {
        name: "C == unsigned_overflow(Rn + imm3)",
        check: PropertyCheck::Custom(prop_adds_imm3_flag_c),
    },
    Property {
        name: "V == signed_overflow(Rn + imm3)",
        check: PropertyCheck::Custom(prop_adds_imm3_flag_v),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::Custom(prop_pc_advance_by_2),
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
        check: PropertyCheck::Custom(prop_subs_imm3_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_subs_imm3_flag_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_subs_imm3_flag_z),
    },
    Property {
        name: "C == !borrow(Rn - imm3) (ARM convention)",
        check: PropertyCheck::Custom(prop_subs_imm3_flag_c),
    },
    Property {
        name: "V == signed_overflow(Rn - imm3)",
        check: PropertyCheck::Custom(prop_subs_imm3_flag_v),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::Custom(prop_pc_advance_by_2),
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
