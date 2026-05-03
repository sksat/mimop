use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 35 — AVR pointer load/store, X-register family (6 specs)
// ---------------------------------------------------------------------------
//
// All six share encoding `1001 00xd dddd hhhh` where `x` selects load
// (0) vs store (1) and the low nibble selects the addressing mode:
//
// | Mnemonic    | Base   | Operation                                    |
// |-------------|--------|----------------------------------------------|
// | LD Rd, X    | 0x900C | Rd ← MEM[X];                                 |
// | LD Rd, X+   | 0x900D | Rd ← MEM[X]; X ← X + 1                       |
// | LD Rd, -X   | 0x900E | X ← X − 1; Rd ← MEM[X]                       |
// | ST X, Rr    | 0x920C | MEM[X] ← Rr                                  |
// | ST X+, Rr   | 0x920D | MEM[X] ← Rr; X ← X + 1                       |
// | ST -X, Rr   | 0x920E | X ← X − 1; MEM[X] ← Rr                       |
//
// Per ATmega328P datasheet §6.4 (LD/ST entries): no SREG effects.
// Encoded register operand `d`/`r` is bound to 0..25 in the spec to
// keep it disjoint from R26/R27 (the X register pair); the aliased
// forms are valid AVR but exercise different post-state arithmetic
// and are deferred to a follow-up step.
//
// # Why basic LD/ST is harder than reg-only specs
//
// Pointer ops touch the data bus. The pointer-aware execute adapter
// [`avr_execute_pointer`] (in mod.rs) pre-loads the SRAM window from
// [`AvrTestState::sram_window`] before `execute()` and reads it back
// after, so this file can phrase memory invariants in terms of the
// `sram_window` slice without worrying about bus plumbing.

// =============================== Properties ===============================

/// LD result: `post.r[d] == pre.sram_window[(addr_used - base)]` where
/// `addr_used` differs per addressing mode.
fn check_ld_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
    addr_used: u16,
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let offset = addr_used.wrapping_sub(pre.sram_window_base) as usize;
    let expected = pre.sram_window[offset];
    if post.cpu.r[d] == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "LD result mismatch: addr={:#06X}, expected r[d]={:#04X}, got {:#04X}",
            addr_used, expected, post.cpu.r[d]
        )))
    }
}

/// ST result: `post.sram_window[(addr_used - base)] == pre.r[r]`. Other
/// SRAM bytes must be unchanged.
fn check_st_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
    addr_used: u16,
) -> Result<(), PropFailure> {
    let r = ops[0] as usize;
    let offset = addr_used.wrapping_sub(pre.sram_window_base) as usize;
    let expected = pre.cpu.r[r];
    if post.sram_window[offset] != expected {
        return Err(PropFailure::new_owned(format!(
            "ST result mismatch: addr={:#06X}, expected mem={:#04X}, got {:#04X}",
            addr_used, expected, post.sram_window[offset]
        )));
    }
    // No other SRAM byte should have changed.
    for (i, (&pre_b, &post_b)) in pre
        .sram_window
        .iter()
        .zip(post.sram_window.iter())
        .enumerate()
    {
        if i == offset {
            continue;
        }
        if pre_b != post_b {
            return Err(PropFailure::new_owned(format!(
                "ST collateral SRAM change at offset {}: pre={:#04X}, post={:#04X}",
                i, pre_b, post_b
            )));
        }
    }
    Ok(())
}

// ============================== LD Rd, X ==============================

fn prop_ldx_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_ld_result(pre, post, ops, pre.cpu.x_reg())
}

fn prop_ldx_x_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.x_reg() == post.cpu.x_reg() {
        Ok(())
    } else {
        Err(PropFailure::new("LD X: X register must be unchanged"))
    }
}

const AVR_LD_X_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == MEM[pre.X]",
        check: PropertyCheck::Custom(prop_ldx_result),
    },
    Property {
        name: "X unchanged",
        check: PropertyCheck::Custom(prop_ldx_x_unchanged),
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

avr_ld_x_spec!(AVR_LD_X, "AVR LD Rd, X", 0x900C, AVR_LD_X_PROPERTIES);

// ============================== LD Rd, X+ =============================

fn prop_ldxinc_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_ld_result(pre, post, ops, pre.cpu.x_reg())
}

fn prop_ldxinc_x_post(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.x_reg().wrapping_add(1);
    if post.cpu.x_reg() == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "LD X+: post.X={:#06X}, expected {:#06X}",
            post.cpu.x_reg(),
            expected
        )))
    }
}

const AVR_LD_X_INC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == MEM[pre.X]",
        check: PropertyCheck::Custom(prop_ldxinc_result),
    },
    Property {
        name: "X post-incremented (X ← X + 1)",
        check: PropertyCheck::Custom(prop_ldxinc_x_post),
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

avr_ld_x_spec!(
    AVR_LD_X_INC,
    "AVR LD Rd, X+",
    0x900D,
    AVR_LD_X_INC_PROPERTIES
);

// ============================== LD Rd, -X =============================

fn prop_ldxdec_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let addr = pre.cpu.x_reg().wrapping_sub(1);
    check_ld_result(pre, post, ops, addr)
}

fn prop_ldxdec_x_post(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.x_reg().wrapping_sub(1);
    if post.cpu.x_reg() == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "LD -X: post.X={:#06X}, expected {:#06X}",
            post.cpu.x_reg(),
            expected
        )))
    }
}

const AVR_LD_X_DEC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == MEM[pre.X - 1]",
        check: PropertyCheck::Custom(prop_ldxdec_result),
    },
    Property {
        name: "X pre-decremented (X ← X - 1)",
        check: PropertyCheck::Custom(prop_ldxdec_x_post),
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

avr_ld_x_spec!(
    AVR_LD_X_DEC,
    "AVR LD Rd, -X",
    0x900E,
    AVR_LD_X_DEC_PROPERTIES
);

// ============================== ST X, Rr ==============================

fn prop_stx_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_st_result(pre, post, ops, pre.cpu.x_reg())
}

fn prop_stx_x_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.x_reg() == post.cpu.x_reg() {
        Ok(())
    } else {
        Err(PropFailure::new("ST X: X register must be unchanged"))
    }
}

fn prop_stx_rr_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let r = ops[0] as usize;
    if pre.cpu.r[r] == post.cpu.r[r] {
        Ok(())
    } else {
        Err(PropFailure::new("ST X: source Rr must be unchanged"))
    }
}

const AVR_ST_X_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "MEM[pre.X] == pre.Rr (and other SRAM bytes unchanged)",
        check: PropertyCheck::Custom(prop_stx_result),
    },
    Property {
        name: "X unchanged",
        check: PropertyCheck::Custom(prop_stx_x_unchanged),
    },
    Property {
        name: "Rr unchanged",
        check: PropertyCheck::Custom(prop_stx_rr_unchanged),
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

avr_ld_x_spec!(AVR_ST_X, "AVR ST X, Rr", 0x920C, AVR_ST_X_PROPERTIES);

// ============================== ST X+, Rr =============================

fn prop_stxinc_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_st_result(pre, post, ops, pre.cpu.x_reg())
}

fn prop_stxinc_x_post(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.x_reg().wrapping_add(1);
    if post.cpu.x_reg() == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "ST X+: post.X={:#06X}, expected {:#06X}",
            post.cpu.x_reg(),
            expected
        )))
    }
}

const AVR_ST_X_INC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "MEM[pre.X] == pre.Rr (and other SRAM bytes unchanged)",
        check: PropertyCheck::Custom(prop_stxinc_result),
    },
    Property {
        name: "X post-incremented (X ← X + 1)",
        check: PropertyCheck::Custom(prop_stxinc_x_post),
    },
    Property {
        name: "Rr unchanged",
        check: PropertyCheck::Custom(prop_stx_rr_unchanged),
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

avr_ld_x_spec!(
    AVR_ST_X_INC,
    "AVR ST X+, Rr",
    0x920D,
    AVR_ST_X_INC_PROPERTIES
);

// ============================== ST -X, Rr =============================

fn prop_stxdec_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let addr = pre.cpu.x_reg().wrapping_sub(1);
    check_st_result(pre, post, ops, addr)
}

fn prop_stxdec_x_post(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.x_reg().wrapping_sub(1);
    if post.cpu.x_reg() == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "ST -X: post.X={:#06X}, expected {:#06X}",
            post.cpu.x_reg(),
            expected
        )))
    }
}

const AVR_ST_X_DEC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "MEM[pre.X - 1] == pre.Rr (and other SRAM bytes unchanged)",
        check: PropertyCheck::Custom(prop_stxdec_result),
    },
    Property {
        name: "X pre-decremented (X ← X - 1)",
        check: PropertyCheck::Custom(prop_stxdec_x_post),
    },
    Property {
        name: "Rr unchanged",
        check: PropertyCheck::Custom(prop_stx_rr_unchanged),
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

avr_ld_x_spec!(
    AVR_ST_X_DEC,
    "AVR ST -X, Rr",
    0x920E,
    AVR_ST_X_DEC_PROPERTIES
);
