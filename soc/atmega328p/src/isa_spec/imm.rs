use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 31 — AVR immediate-form (Rd, K) family
// ---------------------------------------------------------------------------
//
// Six instructions encoded as `oooo_KKKK_dddd_KKKK`, restricting Rd to
// r16..r31 (the "high" half of the GPR file):
//
// | base   | Mnemonic | Operation               | Notes                    |
// |--------|----------|-------------------------|--------------------------|
// | 0xE000 | LDI Rd,K | Rd ← K                  | no flag effects          |
// | 0x7000 | ANDI     | Rd ← Rd AND K           | logic flags (V=0)        |
// | 0x6000 | ORI      | Rd ← Rd OR K            | logic flags (V=0)        |
// | 0x3000 | CPI Rd,K | flags from Rd − K       | no register write        |
// | 0x5000 | SUBI     | Rd ← Rd − K             | sub flags                |
// | 0x4000 | SBCI     | Rd ← Rd − K − pre.C     | sub flags, Z preserved   |
//
// SBCI is the sole spec that depends on pre-state SREG; LDI is the sole
// spec with zero flag effects. The remaining four share sub/logic flag
// shapes with their register-form siblings (SUB / CP / AND / OR).
//
// Custom-property helpers are used for register-result checks because
// `PropertyCheck::RegEq { reg_op }` looks up `post.gpr(operands[reg_op])`,
// but `operands[0]` here holds the *encoded* `d_raw` (0..15), not the
// actual register index (16..31). [`imm_d_reg`] (in the parent module)
// resolves the offset.

// =============================== LDI ===============================
//
// `Rd ← K`. No SREG, SP, or other-register effects.

fn prop_ldi_result(
    _pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = imm_d_reg(ops);
    let k = ops[1] as u8;
    if post.cpu.r[d] == k {
        Ok(())
    } else {
        Err(PropFailure::new("LDI: post.r[d] != K"))
    }
}

const AVR_LDI_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == K",
        check: PropertyCheck::Custom(prop_ldi_result),
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_C),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_Z),
    },
    Property {
        name: "N unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_N),
    },
    Property {
        name: "V unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_V),
    },
    Property {
        name: "S unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_S),
    },
    Property {
        name: "H unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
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

avr_imm_spec!(AVR_LDI, "AVR LDI Rd,K", 0xE000, AVR_LDI_PROPERTIES);

// =============================== ANDI ===============================
//
// `Rd ← Rd AND K; N, Z from result; V ← 0; S ← N ⊕ V (= N here);
// C, H, T, I unchanged`.

fn prop_andi_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = imm_d_reg(ops);
    let k = ops[1] as u8;
    let expected = pre.cpu.r[d] & k;
    if post.cpu.r[d] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ANDI: post.r[d] != Rd & K"))
    }
}

const AVR_ANDI_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd & K",
        check: PropertyCheck::Custom(prop_andi_result),
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                nz_u8(pre.cpu.r[d] & k).0
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                nz_u8(pre.cpu.r[d] & k).1
            },
        },
    },
    Property {
        name: "V flag (always 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |_pre: &AvrTestState, _ops: &[u64]| false,
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_C),
    },
    Property {
        name: "H unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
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

avr_imm_spec!(AVR_ANDI, "AVR ANDI Rd,K", 0x7000, AVR_ANDI_PROPERTIES);

// =============================== ORI ===============================
//
// `Rd ← Rd OR K`. Same flag shape as ANDI (logic family, V=0).

fn prop_ori_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = imm_d_reg(ops);
    let k = ops[1] as u8;
    let expected = pre.cpu.r[d] | k;
    if post.cpu.r[d] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ORI: post.r[d] != Rd | K"))
    }
}

const AVR_ORI_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd | K",
        check: PropertyCheck::Custom(prop_ori_result),
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                nz_u8(pre.cpu.r[d] | k).0
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                nz_u8(pre.cpu.r[d] | k).1
            },
        },
    },
    Property {
        name: "V flag (always 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |_pre: &AvrTestState, _ops: &[u64]| false,
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "C unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_C),
    },
    Property {
        name: "H unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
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

avr_imm_spec!(AVR_ORI, "AVR ORI Rd,K", 0x6000, AVR_ORI_PROPERTIES);

// =============================== CPI ===============================
//
// Compute `Rd − K` for flags only; Rd is **not** modified. Sub flags
// (C, H, N, Z, V, S) updated; T, I unchanged.

fn prop_cpi_rd_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = imm_d_reg(ops);
    if pre.cpu.r[d] == post.cpu.r[d] {
        Ok(())
    } else {
        Err(PropFailure::new("CPI: Rd was modified (must be unchanged)"))
    }
}

const AVR_CPI_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "Rd unchanged",
        check: PropertyCheck::Custom(prop_cpi_rd_unchanged),
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], k, false);
                nz_u8(result).1
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], k, false);
                nz_u8(result).0
            },
        },
    },
    Property {
        name: "C flag (borrow)",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                let (_, borrow, _) = sub_with_borrow_u8(pre.cpu.r[d], k, false);
                borrow
            },
        },
    },
    Property {
        name: "V flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                let (_, _, overflow) = sub_with_borrow_u8(pre.cpu.r[d], k, false);
                overflow
            },
        },
    },
    Property {
        name: "H flag (half borrow)",
        check: PropertyCheck::FlagEq {
            flag: SREG_H,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], k, false);
                half_borrow_sub_u8(pre.cpu.r[d], k, result)
            },
        },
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

avr_imm_spec!(AVR_CPI, "AVR CPI Rd,K", 0x3000, AVR_CPI_PROPERTIES);

// =============================== SUBI ===============================
//
// `Rd ← Rd − K`. Same sub-flag shape as CPI but with the register write.

fn prop_subi_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = imm_d_reg(ops);
    let k = ops[1] as u8;
    let expected = pre.cpu.r[d].wrapping_sub(k);
    if post.cpu.r[d] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUBI: post.r[d] != Rd - K"))
    }
}

const AVR_SUBI_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd - K (mod 256)",
        check: PropertyCheck::Custom(prop_subi_result),
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], k, false);
                nz_u8(result).1
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], k, false);
                nz_u8(result).0
            },
        },
    },
    Property {
        name: "C flag (borrow)",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                let (_, borrow, _) = sub_with_borrow_u8(pre.cpu.r[d], k, false);
                borrow
            },
        },
    },
    Property {
        name: "V flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                let (_, _, overflow) = sub_with_borrow_u8(pre.cpu.r[d], k, false);
                overflow
            },
        },
    },
    Property {
        name: "H flag (half borrow)",
        check: PropertyCheck::FlagEq {
            flag: SREG_H,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], k, false);
                half_borrow_sub_u8(pre.cpu.r[d], k, result)
            },
        },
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

avr_imm_spec!(AVR_SUBI, "AVR SUBI Rd,K", 0x5000, AVR_SUBI_PROPERTIES);

// =============================== SBCI ===============================
//
// `Rd ← Rd − K − pre.C`. **Z is preserved when result is non-zero**: Z
// stays true only when both pre.Z is true AND result is 0; cleared
// whenever result != 0. Mirrors SBC / CPC semantics.
//
// Pre-state seeding: `init_CZ` operand is a 2-bit env value with bit 0
// driving pre.C and bit 1 driving pre.Z, sweeping the 4 polarities.

fn prop_sbci_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = imm_d_reg(ops);
    let k = ops[1] as u8;
    let c_in = pre.cpu.flag(SREG_C);
    let (expected, _, _) = sub_with_borrow_u8(pre.cpu.r[d], k, c_in);
    if post.cpu.r[d] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SBCI: post.r[d] != Rd - K - pre.C"))
    }
}

fn prop_sbci_z_preserve(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = imm_d_reg(ops);
    let k = ops[1] as u8;
    let c_in = pre.cpu.flag(SREG_C);
    let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], k, c_in);
    let expected = if result == 0 {
        pre.cpu.flag(SREG_Z)
    } else {
        false
    };
    if post.cpu.flag(SREG_Z) == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBCI: Z flag must be preserved when result is non-zero, set otherwise",
        ))
    }
}

const AVR_SBCI_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd - K - pre.C",
        check: PropertyCheck::Custom(prop_sbci_result),
    },
    Property {
        name: "Z preserved when result != 0",
        check: PropertyCheck::Custom(prop_sbci_z_preserve),
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                let c_in = pre.cpu.flag(SREG_C);
                let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], k, c_in);
                nz_u8(result).0
            },
        },
    },
    Property {
        name: "C flag (borrow)",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                let c_in = pre.cpu.flag(SREG_C);
                let (_, borrow, _) = sub_with_borrow_u8(pre.cpu.r[d], k, c_in);
                borrow
            },
        },
    },
    Property {
        name: "V flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                let c_in = pre.cpu.flag(SREG_C);
                let (_, _, overflow) = sub_with_borrow_u8(pre.cpu.r[d], k, c_in);
                overflow
            },
        },
    },
    Property {
        name: "H flag (half borrow)",
        check: PropertyCheck::FlagEq {
            flag: SREG_H,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = imm_d_reg(ops);
                let k = ops[1] as u8;
                let c_in = pre.cpu.flag(SREG_C);
                let (result, _, _) = sub_with_borrow_u8(pre.cpu.r[d], k, c_in);
                half_borrow_sub_u8(pre.cpu.r[d], k, result)
            },
        },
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

avr_imm_with_cz_spec!(AVR_SBCI, "AVR SBCI Rd,K", 0x4000, AVR_SBCI_PROPERTIES);
