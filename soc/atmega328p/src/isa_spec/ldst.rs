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
pub(super) fn check_ld_result(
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
pub(super) fn check_st_result(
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

pub(super) fn prop_stx_rr_unchanged(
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

// ---------------------------------------------------------------------------
// Phase S-2 Step 36 — Y / Z pointer family (8 specs)
// ---------------------------------------------------------------------------
//
// LD Rd, Y+ / -Y    (0x9009 / 0x900A)
// LD Rd, Z+ / -Z    (0x9001 / 0x9002)
// ST Y+ / -Y, Rr    (0x9209 / 0x920A)
// ST Z+ / -Z, Rr    (0x9201 / 0x9202)
//
// AVR omits the basic (no inc/dec) `LD Rd, Y` and `LD Rd, Z` from this
// encoding form — those fall under the LDD/STD with q=0 family, handled
// in a separate follow-up. Reuses the [`AvrTestState::sram_window`]
// fixture and pointer-aware execute adapter introduced for the X
// family in Step 35; the only family-level difference is which pointer
// register pair gets seeded by setup.

// =========================== Y-family helpers ============================

fn prop_ldyinc_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_ld_result(pre, post, ops, pre.cpu.y_reg())
}

fn prop_ldyinc_y_post(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.y_reg().wrapping_add(1);
    if post.cpu.y_reg() == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "LD Y+: post.Y={:#06X}, expected {:#06X}",
            post.cpu.y_reg(),
            expected
        )))
    }
}

fn prop_ldydec_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let addr = pre.cpu.y_reg().wrapping_sub(1);
    check_ld_result(pre, post, ops, addr)
}

fn prop_ldydec_y_post(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.y_reg().wrapping_sub(1);
    if post.cpu.y_reg() == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "LD -Y: post.Y={:#06X}, expected {:#06X}",
            post.cpu.y_reg(),
            expected
        )))
    }
}

fn prop_styinc_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_st_result(pre, post, ops, pre.cpu.y_reg())
}

fn prop_styinc_y_post(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.y_reg().wrapping_add(1);
    if post.cpu.y_reg() == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "ST Y+: post.Y={:#06X}, expected {:#06X}",
            post.cpu.y_reg(),
            expected
        )))
    }
}

fn prop_stydec_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let addr = pre.cpu.y_reg().wrapping_sub(1);
    check_st_result(pre, post, ops, addr)
}

fn prop_stydec_y_post(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.y_reg().wrapping_sub(1);
    if post.cpu.y_reg() == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "ST -Y: post.Y={:#06X}, expected {:#06X}",
            post.cpu.y_reg(),
            expected
        )))
    }
}

// ============================== LD Rd, Y+ =============================

const AVR_LD_Y_INC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == MEM[pre.Y]",
        check: PropertyCheck::Custom(prop_ldyinc_result),
    },
    Property {
        name: "Y post-incremented (Y ← Y + 1)",
        check: PropertyCheck::Custom(prop_ldyinc_y_post),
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

avr_ld_y_spec!(
    AVR_LD_Y_INC,
    "AVR LD Rd, Y+",
    0x9009,
    AVR_LD_Y_INC_PROPERTIES
);

// ============================== LD Rd, -Y =============================

const AVR_LD_Y_DEC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == MEM[pre.Y - 1]",
        check: PropertyCheck::Custom(prop_ldydec_result),
    },
    Property {
        name: "Y pre-decremented (Y ← Y - 1)",
        check: PropertyCheck::Custom(prop_ldydec_y_post),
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

avr_ld_y_spec!(
    AVR_LD_Y_DEC,
    "AVR LD Rd, -Y",
    0x900A,
    AVR_LD_Y_DEC_PROPERTIES
);

// ============================== ST Y+, Rr =============================

const AVR_ST_Y_INC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "MEM[pre.Y] == pre.Rr (and other SRAM bytes unchanged)",
        check: PropertyCheck::Custom(prop_styinc_result),
    },
    Property {
        name: "Y post-incremented (Y ← Y + 1)",
        check: PropertyCheck::Custom(prop_styinc_y_post),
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

avr_ld_y_spec!(
    AVR_ST_Y_INC,
    "AVR ST Y+, Rr",
    0x9209,
    AVR_ST_Y_INC_PROPERTIES
);

// ============================== ST -Y, Rr =============================

const AVR_ST_Y_DEC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "MEM[pre.Y - 1] == pre.Rr (and other SRAM bytes unchanged)",
        check: PropertyCheck::Custom(prop_stydec_result),
    },
    Property {
        name: "Y pre-decremented (Y ← Y - 1)",
        check: PropertyCheck::Custom(prop_stydec_y_post),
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

avr_ld_y_spec!(
    AVR_ST_Y_DEC,
    "AVR ST -Y, Rr",
    0x920A,
    AVR_ST_Y_DEC_PROPERTIES
);

// =========================== Z-family helpers ============================

fn prop_ldzinc_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_ld_result(pre, post, ops, pre.cpu.z_reg())
}

fn prop_ldzinc_z_post(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.z_reg().wrapping_add(1);
    if post.cpu.z_reg() == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "LD Z+: post.Z={:#06X}, expected {:#06X}",
            post.cpu.z_reg(),
            expected
        )))
    }
}

fn prop_ldzdec_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let addr = pre.cpu.z_reg().wrapping_sub(1);
    check_ld_result(pre, post, ops, addr)
}

fn prop_ldzdec_z_post(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.z_reg().wrapping_sub(1);
    if post.cpu.z_reg() == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "LD -Z: post.Z={:#06X}, expected {:#06X}",
            post.cpu.z_reg(),
            expected
        )))
    }
}

fn prop_stzinc_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_st_result(pre, post, ops, pre.cpu.z_reg())
}

fn prop_stzinc_z_post(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.z_reg().wrapping_add(1);
    if post.cpu.z_reg() == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "ST Z+: post.Z={:#06X}, expected {:#06X}",
            post.cpu.z_reg(),
            expected
        )))
    }
}

fn prop_stzdec_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let addr = pre.cpu.z_reg().wrapping_sub(1);
    check_st_result(pre, post, ops, addr)
}

fn prop_stzdec_z_post(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.z_reg().wrapping_sub(1);
    if post.cpu.z_reg() == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "ST -Z: post.Z={:#06X}, expected {:#06X}",
            post.cpu.z_reg(),
            expected
        )))
    }
}

// ============================== LD Rd, Z+ =============================

const AVR_LD_Z_INC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == MEM[pre.Z]",
        check: PropertyCheck::Custom(prop_ldzinc_result),
    },
    Property {
        name: "Z post-incremented (Z ← Z + 1)",
        check: PropertyCheck::Custom(prop_ldzinc_z_post),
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

avr_ld_z_spec!(
    AVR_LD_Z_INC,
    "AVR LD Rd, Z+",
    0x9001,
    AVR_LD_Z_INC_PROPERTIES
);

// ============================== LD Rd, -Z =============================

const AVR_LD_Z_DEC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == MEM[pre.Z - 1]",
        check: PropertyCheck::Custom(prop_ldzdec_result),
    },
    Property {
        name: "Z pre-decremented (Z ← Z - 1)",
        check: PropertyCheck::Custom(prop_ldzdec_z_post),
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

avr_ld_z_spec!(
    AVR_LD_Z_DEC,
    "AVR LD Rd, -Z",
    0x9002,
    AVR_LD_Z_DEC_PROPERTIES
);

// ============================== ST Z+, Rr =============================

const AVR_ST_Z_INC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "MEM[pre.Z] == pre.Rr (and other SRAM bytes unchanged)",
        check: PropertyCheck::Custom(prop_stzinc_result),
    },
    Property {
        name: "Z post-incremented (Z ← Z + 1)",
        check: PropertyCheck::Custom(prop_stzinc_z_post),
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

avr_ld_z_spec!(
    AVR_ST_Z_INC,
    "AVR ST Z+, Rr",
    0x9201,
    AVR_ST_Z_INC_PROPERTIES
);

// ============================== ST -Z, Rr =============================

const AVR_ST_Z_DEC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "MEM[pre.Z - 1] == pre.Rr (and other SRAM bytes unchanged)",
        check: PropertyCheck::Custom(prop_stzdec_result),
    },
    Property {
        name: "Z pre-decremented (Z ← Z - 1)",
        check: PropertyCheck::Custom(prop_stzdec_z_post),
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

avr_ld_z_spec!(
    AVR_ST_Z_DEC,
    "AVR ST -Z, Rr",
    0x9202,
    AVR_ST_Z_DEC_PROPERTIES
);

// ---------------------------------------------------------------------------
// Phase S-2 Step 37 — LDD/STD with displacement (4 specs)
// ---------------------------------------------------------------------------
//
// LDD Rd, Y+q   (0x8008 base)
// LDD Rd, Z+q   (0x8000 base)
// STD Y+q, Rr   (0x8208 base)
// STD Z+q, Rr   (0x8200 base)
//
// q ∈ 0..63 unsigned displacement. `q == 0` covers the basic
// `LD Rd, Y` / `LD Rd, Z` / `ST Y, Rr` / `ST Z, Rr` mnemonics that
// AVR's encoding form 0x900x/0x920x omits. The 128-byte sram_window
// (bumped this step) accommodates `ptr_offset + q` up to 126.

// =========================== LDD/STD helpers =============================

fn prop_lddy_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let addr = pre.cpu.y_reg().wrapping_add(ldd_q(ops));
    check_ld_result(pre, post, ops, addr)
}

fn prop_lddy_y_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.y_reg() == post.cpu.y_reg() {
        Ok(())
    } else {
        Err(PropFailure::new("LDD Y+q: Y register must be unchanged"))
    }
}

fn prop_lddz_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let addr = pre.cpu.z_reg().wrapping_add(ldd_q(ops));
    check_ld_result(pre, post, ops, addr)
}

fn prop_lddz_z_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.z_reg() == post.cpu.z_reg() {
        Ok(())
    } else {
        Err(PropFailure::new("LDD Z+q: Z register must be unchanged"))
    }
}

fn prop_stdy_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let addr = pre.cpu.y_reg().wrapping_add(ldd_q(ops));
    check_st_result(pre, post, ops, addr)
}

fn prop_stdy_y_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.y_reg() == post.cpu.y_reg() {
        Ok(())
    } else {
        Err(PropFailure::new("STD Y+q: Y register must be unchanged"))
    }
}

fn prop_stdz_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let addr = pre.cpu.z_reg().wrapping_add(ldd_q(ops));
    check_st_result(pre, post, ops, addr)
}

fn prop_stdz_z_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.z_reg() == post.cpu.z_reg() {
        Ok(())
    } else {
        Err(PropFailure::new("STD Z+q: Z register must be unchanged"))
    }
}

// ============================ LDD Rd, Y+q ===============================

const AVR_LDD_Y_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == MEM[pre.Y + q]",
        check: PropertyCheck::Custom(prop_lddy_result),
    },
    Property {
        name: "Y unchanged",
        check: PropertyCheck::Custom(prop_lddy_y_unchanged),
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

avr_ldd_y_spec!(AVR_LDD_Y, "AVR LDD Rd, Y+q", 0x8008, AVR_LDD_Y_PROPERTIES);

// ============================ LDD Rd, Z+q ===============================

const AVR_LDD_Z_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == MEM[pre.Z + q]",
        check: PropertyCheck::Custom(prop_lddz_result),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::Custom(prop_lddz_z_unchanged),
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

avr_ldd_z_spec!(AVR_LDD_Z, "AVR LDD Rd, Z+q", 0x8000, AVR_LDD_Z_PROPERTIES);

// ============================ STD Y+q, Rr ===============================

const AVR_STD_Y_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "MEM[pre.Y + q] == pre.Rr (and other SRAM bytes unchanged)",
        check: PropertyCheck::Custom(prop_stdy_result),
    },
    Property {
        name: "Y unchanged",
        check: PropertyCheck::Custom(prop_stdy_y_unchanged),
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

avr_ldd_y_spec!(AVR_STD_Y, "AVR STD Y+q, Rr", 0x8208, AVR_STD_Y_PROPERTIES);

// ============================ STD Z+q, Rr ===============================

const AVR_STD_Z_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "MEM[pre.Z + q] == pre.Rr (and other SRAM bytes unchanged)",
        check: PropertyCheck::Custom(prop_stdz_result),
    },
    Property {
        name: "Z unchanged",
        check: PropertyCheck::Custom(prop_stdz_z_unchanged),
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

avr_ldd_z_spec!(AVR_STD_Z, "AVR STD Z+q, Rr", 0x8200, AVR_STD_Z_PROPERTIES);

// ---------------------------------------------------------------------------
// Phase S-2 Step 38 — LDS / STS (32-bit absolute address, 2-word)
// ---------------------------------------------------------------------------
//
// LDS Rd, k    word1=0x9000|(d<<4), word2=k   Rd ← MEM[k]
// STS k, Rr    word1=0x9200|(r<<4), word2=k   MEM[k] ← Rr
//
// First AVR specs with `width: 4` (2-word instruction). The runner
// assembles both halves; setup hand-writes the 4 LE bytes into
// `state.flash[0..4]` for the Harvard fetch path. PC advances by 2
// words = 4 bytes.
//
// Operand layout: `[d, k, init_mem_seed, init_Rd]`. `k` is constrained
// to the 128-byte sram_window (0x0100..=0x017F) so the addressed byte
// always lands in seeded memory.

// =============================== LDS ===============================

const AVR_LDS_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == MEM[k]",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let k = ops[1] as u16;
                let offset = (k - pre.sram_window_base) as usize;
                pre.sram_window[offset] as u64
            },
        },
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
        name: "PC advances by 2 words (4 bytes)",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

avr_lds_spec!(AVR_LDS, "AVR LDS Rd, k", 0x9000, AVR_LDS_PROPERTIES);

// =============================== STS ===============================

fn prop_sts_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let k = ops[1] as u16;
    check_st_result(pre, post, ops, k)
}

const AVR_STS_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "MEM[k] == pre.Rr (and other SRAM bytes unchanged)",
        check: PropertyCheck::Custom(prop_sts_result),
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
        name: "PC advances by 2 words (4 bytes)",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

avr_lds_spec!(AVR_STS, "AVR STS k, Rr", 0x9200, AVR_STS_PROPERTIES);
