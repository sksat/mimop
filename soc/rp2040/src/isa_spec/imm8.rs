use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 11 — Thumb-16 MOV/CMP/ADD/SUB (imm8)
// ---------------------------------------------------------------------------
//
// Encoding family: `001 op[2] Rdn[3] imm8[8]` where
//   `op = 00` → MOVS (base 0x2000)
//   `op = 01` → CMP  (base 0x2800, flag-only)
//   `op = 10` → ADDS (base 0x3000)
//   `op = 11` → SUBS (base 0x3800)
//
// All four share the field layout `{ Rdn: [8..10], imm8: [0..7] }`
// but the operand *application* differs:
//
// * **MOVS imm8** has only 2 operands (`Rd`, `imm8`). `Rd` is
//   destination-only — no init needed — so there is no environment
//   operand at all. This is the first Phase S spec with an empty
//   environment tail. Also: N is **structurally false** for MOVS
//   imm8 (imm8 ≤ 0xFF → bit31 = 0), and C/V are unchanged.
// * **CMP imm8** is flag-only. Operand layout `[Rn, imm8, init_Rn]`.
//   Reference formula is the same as CMP reg: `AddWithCarry(Rn,
//   NOT(imm8), 1)` (ARM "no-borrow" C). Rn must not be written.
// * **ADDS/SUBS imm8** are 2-operand in ARM sense (same register is
//   both source and destination), distinct from ADDS/SUBS imm3's
//   3-register (Rd, Rn, imm3) form. Operand layout
//   `[Rdn, imm8, init_Rdn]`.
//
// Shared field layout:
const IMM8_FORM_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rdn",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

/// Setup for CMP/ADDS/SUBS imm8: seed the source register (`Rdn` or
/// `Rn`, depending on the mnemonic) from the environment operand at
/// `ops[2]`. `Rdn` itself is at `ops[0]` and is an encoded register
/// index (0-7). No-op for MOVS imm8 (which has no environment
/// operand) — see [`setup_noop_imm8`].
fn setup_imm8_form_rdn(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rdn = ops[0] as usize;
    state.reg.r[rdn] = ops[2] as u32;
}

/// No-op setup for MOVS imm8: `Rd` is destination-only (overwritten
/// unconditionally by the instruction), so there is nothing for
/// setup to seed.
fn setup_noop_imm8(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

// ---------------------------------------------------------------------------
// MOVS Rd, #imm8 (Thumb-16 T1)
// ---------------------------------------------------------------------------
//
// Encoding: `00100 Rd[3] imm8[8]` → base 0x2000. Operation:
// `Rd = ZeroExtend(imm8, 32); N = 0; Z = (imm8 == 0); C, V unchanged`.
// (ARM ARM A8.8.102.)

fn prop_movs_imm8_result(_: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let imm8 = ops[1] as u32;
    if post.reg.r[rd] == imm8 {
        Ok(())
    } else {
        Err(PropFailure::new("MOVS imm8 result mismatch"))
    }
}

fn prop_movs_imm8_flag_n(_: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    // imm8 ≤ 0xFF so bit31 is always 0 → N must always be false.
    if !post.reg.apsr.n {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MOVS imm8 N must always be false (imm8 ≤ 0xFF)",
        ))
    }
}

fn prop_movs_imm8_flag_z(_: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let imm8 = ops[1] as u32;
    if post.reg.apsr.z == (imm8 == 0) {
        Ok(())
    } else {
        Err(PropFailure::new("MOVS imm8 Z flag mismatch"))
    }
}

const MOVS_IMM8_ENCODING: Encoding = Encoding {
    base: 0x0000_2000,
    width: 2,
    operand_fields: IMM8_FORM_FIELDS,
};

const MOVS_IMM8_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rdn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const MOVS_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == imm8",
        check: PropertyCheck::Custom(prop_movs_imm8_result),
    },
    Property {
        name: "N == false (imm8 ≤ 0xFF)",
        check: PropertyCheck::Custom(prop_movs_imm8_flag_n),
    },
    Property {
        name: "Z == (imm8 == 0)",
        check: PropertyCheck::Custom(prop_movs_imm8_flag_z),
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::Custom(prop_c_unchanged),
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

/// RP2040 Thumb-16 `MOVS Rd, #imm8` (T1) specification.
pub const MOVS_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "MOVS (Thumb-16, imm8)",
    encoding: MOVS_IMM8_ENCODING,
    operands: MOVS_IMM8_OPERANDS,
    setup: setup_noop_imm8,
    execute: execute_thumb16,
    properties: MOVS_IMM8_PROPERTIES,
};

// ---------------------------------------------------------------------------
// CMP Rn, #imm8 (Thumb-16 T1) — flag-only
// ---------------------------------------------------------------------------
//
// Encoding: `00101 Rn[3] imm8[8]` → base 0x2800. Operation:
// `(result, C, V) = AddWithCarry(Rn, NOT(imm8), 1);
// N, Z from result; Rn unchanged`. Same flag semantics as CMP reg
// (Step 6) but with an 8-bit immediate instead of a register operand.

fn prop_cmp_imm8_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], !imm8, true);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("CMP imm8 N flag mismatch"))
    }
}

fn prop_cmp_imm8_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rn], !imm8, true);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("CMP imm8 Z flag mismatch"))
    }
}

fn prop_cmp_imm8_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rn], !imm8, true);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new(
            "CMP imm8 C flag mismatch (C=1 means no borrow)",
        ))
    }
}

fn prop_cmp_imm8_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rn], !imm8, true);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("CMP imm8 V flag mismatch"))
    }
}

fn prop_cmp_imm8_rn_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "CMP imm8 must not write Rn (flag-only op)",
        ))
    }
}

const CMP_IMM8_ENCODING: Encoding = Encoding {
    base: 0x0000_2800,
    width: 2,
    operand_fields: IMM8_FORM_FIELDS,
};

/// Operand layout shared by CMP/ADDS/SUBS imm8:
/// `[Rdn(encoded reg), imm8(encoded), init_Rdn(env u32)]`.
const IMM8_FORM_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rdn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_Rdn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const CMP_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "N == bit31(Rn - imm8)",
        check: PropertyCheck::Custom(prop_cmp_imm8_flag_n),
    },
    Property {
        name: "Z == (Rn - imm8 == 0)",
        check: PropertyCheck::Custom(prop_cmp_imm8_flag_z),
    },
    Property {
        name: "C == !borrow(Rn - imm8) (ARM convention)",
        check: PropertyCheck::Custom(prop_cmp_imm8_flag_c),
    },
    Property {
        name: "V == signed_overflow(Rn - imm8)",
        check: PropertyCheck::Custom(prop_cmp_imm8_flag_v),
    },
    Property {
        name: "Rn unchanged (flag-only)",
        check: PropertyCheck::Custom(prop_cmp_imm8_rn_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::Custom(prop_pc_advance_by_2),
    },
];

/// RP2040 Thumb-16 `CMP Rn, #imm8` (T1) specification.
pub const CMP_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "CMP (Thumb-16, imm8)",
    encoding: CMP_IMM8_ENCODING,
    operands: IMM8_FORM_OPERANDS,
    setup: setup_imm8_form_rdn,
    execute: execute_thumb16,
    properties: CMP_IMM8_PROPERTIES,
};

// ---------------------------------------------------------------------------
// ADDS Rdn, #imm8 (Thumb-16 T2)
// ---------------------------------------------------------------------------
//
// Encoding: `00110 Rdn[3] imm8[8]` → base 0x3000. Operation:
// `Rdn = AddWithCarry(Rdn, imm8, 0); NZCV from result`. Distinct
// from ADDS imm3 (which uses 3-register layout `Rd, Rn, imm3`):
// here the destination and source are the same register.

fn prop_adds_imm8_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (expected, _, _) = add_with_carry_u32(pre.reg.r[rdn], imm8, false);
    if post.reg.r[rdn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm8 result mismatch"))
    }
}

fn prop_adds_imm8_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rdn], imm8, false);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm8 N flag mismatch"))
    }
}

fn prop_adds_imm8_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rdn], imm8, false);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm8 Z flag mismatch"))
    }
}

fn prop_adds_imm8_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rdn], imm8, false);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm8 C flag mismatch"))
    }
}

fn prop_adds_imm8_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rdn], imm8, false);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("ADDS imm8 V flag mismatch"))
    }
}

const ADDS_IMM8_ENCODING: Encoding = Encoding {
    base: 0x0000_3000,
    width: 2,
    operand_fields: IMM8_FORM_FIELDS,
};

const ADDS_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn + imm8",
        check: PropertyCheck::Custom(prop_adds_imm8_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_adds_imm8_flag_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_adds_imm8_flag_z),
    },
    Property {
        name: "C == unsigned_overflow(Rdn + imm8)",
        check: PropertyCheck::Custom(prop_adds_imm8_flag_c),
    },
    Property {
        name: "V == signed_overflow(Rdn + imm8)",
        check: PropertyCheck::Custom(prop_adds_imm8_flag_v),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::Custom(prop_pc_advance_by_2),
    },
];

/// RP2040 Thumb-16 `ADDS Rdn, #imm8` (T2) specification.
pub const ADDS_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADDS (Thumb-16, imm8)",
    encoding: ADDS_IMM8_ENCODING,
    operands: IMM8_FORM_OPERANDS,
    setup: setup_imm8_form_rdn,
    execute: execute_thumb16,
    properties: ADDS_IMM8_PROPERTIES,
};

// ---------------------------------------------------------------------------
// SUBS Rdn, #imm8 (Thumb-16 T2)
// ---------------------------------------------------------------------------
//
// Encoding: `00111 Rdn[3] imm8[8]` → base 0x3800. Operation:
// `Rdn = AddWithCarry(Rdn, NOT(imm8), 1); NZCV from result`.
// ARM "no-borrow" C convention (C=1 when the subtraction did not
// underflow). Same shape as SUBS imm3 but with a larger immediate
// and 2-operand Rdn layout.

fn prop_subs_imm8_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let expected = pre.reg.r[rdn].wrapping_sub(imm8);
    if post.reg.r[rdn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS imm8 result mismatch"))
    }
}

fn prop_subs_imm8_flag_n(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rdn], !imm8, true);
    let (n, _) = nz_u32(result);
    if post.reg.apsr.n == n {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS imm8 N flag mismatch"))
    }
}

fn prop_subs_imm8_flag_z(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (result, _, _) = add_with_carry_u32(pre.reg.r[rdn], !imm8, true);
    let (_, z) = nz_u32(result);
    if post.reg.apsr.z == z {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS imm8 Z flag mismatch"))
    }
}

fn prop_subs_imm8_flag_c(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (_, carry, _) = add_with_carry_u32(pre.reg.r[rdn], !imm8, true);
    if post.reg.apsr.c == carry {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SUBS imm8 C flag mismatch (C=1 means no borrow)",
        ))
    }
}

fn prop_subs_imm8_flag_v(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rdn = ops[0] as usize;
    let imm8 = ops[1] as u32;
    let (_, _, overflow) = add_with_carry_u32(pre.reg.r[rdn], !imm8, true);
    if post.reg.apsr.v == overflow {
        Ok(())
    } else {
        Err(PropFailure::new("SUBS imm8 V flag mismatch"))
    }
}

const SUBS_IMM8_ENCODING: Encoding = Encoding {
    base: 0x0000_3800,
    width: 2,
    operand_fields: IMM8_FORM_FIELDS,
};

const SUBS_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "result == Rdn - imm8",
        check: PropertyCheck::Custom(prop_subs_imm8_result),
    },
    Property {
        name: "N == bit31(result)",
        check: PropertyCheck::Custom(prop_subs_imm8_flag_n),
    },
    Property {
        name: "Z == (result == 0)",
        check: PropertyCheck::Custom(prop_subs_imm8_flag_z),
    },
    Property {
        name: "C == !borrow(Rdn - imm8) (ARM convention)",
        check: PropertyCheck::Custom(prop_subs_imm8_flag_c),
    },
    Property {
        name: "V == signed_overflow(Rdn - imm8)",
        check: PropertyCheck::Custom(prop_subs_imm8_flag_v),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::Custom(prop_pc_advance_by_2),
    },
];

/// RP2040 Thumb-16 `SUBS Rdn, #imm8` (T2) specification.
pub const SUBS_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUBS (Thumb-16, imm8)",
    encoding: SUBS_IMM8_ENCODING,
    operands: IMM8_FORM_OPERANDS,
    setup: setup_imm8_form_rdn,
    execute: execute_thumb16,
    properties: SUBS_IMM8_PROPERTIES,
};
