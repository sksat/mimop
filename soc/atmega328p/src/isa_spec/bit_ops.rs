use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 43 — AVR bit-manipulation primitives (4 specs)
// ---------------------------------------------------------------------------
//
// BSET s    (0x9408 | s<<4)   SREG[s] ← 1
// BCLR s    (0x9488 | s<<4)   SREG[s] ← 0
// BLD Rd, b (0xF800 | d<<4 | b)  Rd[b] ← SREG.T
// BST Rd, b (0xFA00 | d<<4 | b)  SREG.T ← Rd[b]

// =========================== BSET / BCLR helpers ============================

/// SREG bit `s` matches the expected post-state value (true for BSET,
/// false for BCLR), and the other 7 bits are preserved.
fn check_bset_or_bclr(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
    expected_bit: bool,
) -> Result<(), PropFailure> {
    let s = ops[0] as u8;
    if post.cpu.flag(s) != expected_bit {
        return Err(PropFailure::new_owned(format!(
            "BSET/BCLR: SREG[{}] expected {}, got {}",
            s,
            expected_bit,
            post.cpu.flag(s)
        )));
    }
    // Other bits unchanged. Mask out bit `s`.
    let mask = !(1u8 << s);
    if (pre.cpu.sreg & mask) != (post.cpu.sreg & mask) {
        return Err(PropFailure::new_owned(format!(
            "BSET/BCLR: non-target SREG bits changed: pre={:#04X}, post={:#04X}, s={}",
            pre.cpu.sreg, post.cpu.sreg, s
        )));
    }
    Ok(())
}

// =============================== BSET ===============================

fn prop_bset(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    check_bset_or_bclr(pre, post, ops, true)
}

const AVR_BSET_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "SREG[s] ← 1; other bits unchanged",
        check: PropertyCheck::Custom(prop_bset),
    },
    Property {
        name: "all GPRs (r0..r31) unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_all_gprs_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_sp_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const AVR_BSET: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR BSET s",
    encoding: Encoding {
        base: 0x0000_9408,
        width: 2,
        operand_fields: AVR_BSET_FIELDS,
    },
    operands: AVR_BSET_OPERANDS,
    setup: setup_avr_bset,
    execute: avr_execute_rd_rr,
    properties: AVR_BSET_PROPERTIES,
};

// =============================== BCLR ===============================

fn prop_bclr(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    check_bset_or_bclr(pre, post, ops, false)
}

const AVR_BCLR_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "SREG[s] ← 0; other bits unchanged",
        check: PropertyCheck::Custom(prop_bclr),
    },
    Property {
        name: "all GPRs (r0..r31) unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_all_gprs_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_sp_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const AVR_BCLR: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR BCLR s",
    encoding: Encoding {
        base: 0x0000_9488,
        width: 2,
        operand_fields: AVR_BSET_FIELDS,
    },
    operands: AVR_BSET_OPERANDS,
    setup: setup_avr_bclr,
    execute: avr_execute_rd_rr,
    properties: AVR_BCLR_PROPERTIES,
};

// =============================== BLD ===============================
//
// `Rd[b] ← SREG.T`. All other bits of Rd are preserved; SREG entirely
// preserved (including T itself).

fn prop_bld_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let b = ops[1] as u8;
    let pre_rd = pre.cpu.r[d];
    let t = pre.cpu.flag(SREG_T);
    let expected = if t {
        pre_rd | (1 << b)
    } else {
        pre_rd & !(1 << b)
    };
    if post.cpu.r[d] == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "BLD r{}, {}: expected {:#04X} (T={}, pre.r={:#04X}), got {:#04X}",
            d, b, expected, t, pre_rd, post.cpu.r[d]
        )))
    }
}

fn prop_bld_other_regs_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    for i in 0..32 {
        if i == d {
            continue;
        }
        if pre.cpu.r[i] != post.cpu.r[i] {
            return Err(PropFailure::new_owned(format!(
                "BLD must not modify r{} (only Rd = r{})",
                i, d
            )));
        }
    }
    Ok(())
}

const AVR_BLD_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "Rd[b] ← SREG.T; other bits of Rd unchanged",
        check: PropertyCheck::Custom(prop_bld_result),
    },
    Property {
        name: "all other GPRs unchanged",
        check: PropertyCheck::Custom(prop_bld_other_regs_unchanged),
    },
    Property {
        name: "all SREG bits unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_sreg_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_sp_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const AVR_BLD: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR BLD Rd, b",
    encoding: Encoding {
        base: 0x0000_F800,
        width: 2,
        operand_fields: AVR_BLD_BST_FIELDS,
    },
    operands: AVR_BLD_OPERANDS,
    setup: setup_avr_bld,
    execute: avr_execute_rd_rr,
    properties: AVR_BLD_PROPERTIES,
};

// =============================== BST ===============================
//
// `SREG.T ← Rd[b]`. Rd entirely preserved; only SREG.T changes.

fn prop_bst_t(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let b = ops[1] as u8;
    let expected_t = (pre.cpu.r[d] & (1 << b)) != 0;
    if post.cpu.flag(SREG_T) != expected_t {
        return Err(PropFailure::new_owned(format!(
            "BST r{}, {}: SREG.T expected {} (pre.r={:#04X}), got {}",
            d,
            b,
            expected_t,
            pre.cpu.r[d],
            post.cpu.flag(SREG_T)
        )));
    }
    // Non-T SREG bits unchanged.
    let mask_other = !(1u8 << SREG_T);
    if (pre.cpu.sreg & mask_other) != (post.cpu.sreg & mask_other) {
        return Err(PropFailure::new_owned(format!(
            "BST: non-T SREG bits changed: pre={:#04X}, post={:#04X}",
            pre.cpu.sreg, post.cpu.sreg
        )));
    }
    Ok(())
}

const AVR_BST_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "SREG.T ← pre.Rd[b]; other SREG bits unchanged",
        check: PropertyCheck::Custom(prop_bst_t),
    },
    Property {
        name: "all GPRs (r0..r31) unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_all_gprs_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_sp_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const AVR_BST: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR BST Rd, b",
    encoding: Encoding {
        base: 0x0000_FA00,
        width: 2,
        operand_fields: AVR_BLD_BST_FIELDS,
    },
    operands: AVR_BST_OPERANDS,
    setup: setup_avr_bst,
    execute: avr_execute_rd_rr,
    properties: AVR_BST_PROPERTIES,
};
