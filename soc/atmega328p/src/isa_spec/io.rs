use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 45 — AVR IN / OUT (2 specs)
// ---------------------------------------------------------------------------
//
// IN  Rd, A    (0xB000 base)   Rd ← MEM[0x20 + A]
// OUT A, Rr    (0xB800 base)   MEM[0x20 + A] ← Rr
//
// First specs to use the I/O register space (`Atmega328pBus::io_regs`)
// via the new `AvrTestState::io_window` mirror and `avr_execute_io`
// adapter. See mod.rs section header for the PINx-exclusion rationale.

// =============================== IN ===============================

fn prop_in_result(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let a = ops[1] as usize;
    let expected = pre.io_window[a];
    if post.cpu.r[d] == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "IN r{}, 0x{:02X}: expected {:#04X}, got {:#04X}",
            d, a, expected, post.cpu.r[d]
        )))
    }
}

fn prop_in_other_regs_unchanged(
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
                "IN must not modify r{} (only Rd = r{})",
                i, d
            )));
        }
    }
    Ok(())
}

fn prop_io_window_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.io_window == post.io_window {
        Ok(())
    } else {
        Err(PropFailure::new(
            "IN must not modify any I/O register (read-only access)",
        ))
    }
}

const AVR_IN_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "Rd ← pre.io_window[a]",
        check: PropertyCheck::Custom(prop_in_result),
    },
    Property {
        name: "all other GPRs unchanged",
        check: PropertyCheck::Custom(prop_in_other_regs_unchanged),
    },
    Property {
        name: "I/O window unchanged (IN is read-only)",
        check: PropertyCheck::Custom(prop_io_window_unchanged),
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

pub const AVR_IN: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR IN Rd, A",
    encoding: Encoding {
        base: 0x0000_B000,
        width: 2,
        operand_fields: AVR_IN_OUT_FIELDS,
    },
    operands: AVR_IN_OPERANDS,
    setup: setup_avr_in,
    execute: avr_execute_io,
    properties: AVR_IN_PROPERTIES,
};

// =============================== OUT ===============================

fn prop_out_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let r = ops[0] as usize;
    let a = ops[1] as usize;
    let expected = pre.cpu.r[r];
    if post.io_window[a] != expected {
        return Err(PropFailure::new_owned(format!(
            "OUT 0x{:02X}, r{}: expected io[{:02X}] = {:#04X}, got {:#04X}",
            a, r, a, expected, post.io_window[a]
        )));
    }
    // Other I/O bytes unchanged.
    for i in 0..pre.io_window.len() {
        if i == a {
            continue;
        }
        if pre.io_window[i] != post.io_window[i] {
            return Err(PropFailure::new_owned(format!(
                "OUT collateral I/O change at A=0x{:02X}: pre={:#04X}, post={:#04X}",
                i, pre.io_window[i], post.io_window[i]
            )));
        }
    }
    Ok(())
}

fn prop_out_rr_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let r = ops[0] as usize;
    if pre.cpu.r[r] == post.cpu.r[r] {
        Ok(())
    } else {
        Err(PropFailure::new("OUT: source Rr must be unchanged"))
    }
}

const AVR_OUT_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "io_window[a] ← pre.Rr (and other I/O bytes unchanged)",
        check: PropertyCheck::Custom(prop_out_result),
    },
    Property {
        name: "Rr unchanged",
        check: PropertyCheck::Custom(prop_out_rr_unchanged),
    },
    Property {
        name: "all GPRs (r0..r31) unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_all_gprs_unchanged),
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

pub const AVR_OUT: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR OUT A, Rr",
    encoding: Encoding {
        base: 0x0000_B800,
        width: 2,
        operand_fields: AVR_IN_OUT_FIELDS,
    },
    operands: AVR_OUT_OPERANDS,
    setup: setup_avr_out,
    execute: avr_execute_io,
    properties: AVR_OUT_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 46 — AVR CBI / SBI (2 specs)
// ---------------------------------------------------------------------------
//
// CBI A, b   (0x9800 | a<<3 | b)   io[A] ← io[A] & ~(1<<b)
// SBI A, b   (0x9A00 | a<<3 | b)   io[A] ← io[A] |  (1<<b)
//
// Single-bit clear/set on the lower I/O register space (A 0..=31 →
// data 0x20..=0x3F). PINx excluded; A range 16..=31. Reuses
// `io_window` and `avr_execute_io` from Step 45.

// =========================== CBI / SBI helpers ============================

/// Verify the result of CBI / SBI. Two address regimes:
///
/// - **PINx** (A ∈ {3, 6, 9}): the bus diverts the write into
///   `pinx_written` (not `io_regs`). The property checks the
///   pinx_window mirror: SBI A,b stores `1<<b` (the toggle mask),
///   CBI A,b stores `0` (no toggle). The corresponding pinx_dirty
///   bit must be set, distinguishing "actually wrote" from "no write".
///   io_regs (= io_window) at index `a` must be unchanged.
///
/// - **Other addresses**: io_regs[a] = pre_byte op mask (set or clear).
///
/// In both regimes, every other I/O byte must be unchanged.
fn check_cbi_sbi_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
    is_set: bool,
) -> Result<(), PropFailure> {
    let a = ops[0] as usize;
    let b = ops[1] as u8;
    let mask = 1u8 << b;
    let pre_byte = pre.io_window[a];

    let mnemonic = if is_set { "SBI" } else { "CBI" };

    if is_pinx_a(a as u8) {
        // PINx routing path.
        let pinx_idx = match a {
            3 => 0, // PINB
            6 => 1, // PINC
            9 => 2, // PIND
            _ => unreachable!(),
        };
        let expected_pinx = if is_set { mask } else { 0 };
        if !post.pinx_dirty[pinx_idx] {
            return Err(PropFailure::new_owned(format!(
                "{} A={} (PINx idx {}): pinx_dirty must be set",
                mnemonic, a, pinx_idx
            )));
        }
        if post.pinx_window[pinx_idx] != expected_pinx {
            return Err(PropFailure::new_owned(format!(
                "{} A={} (PINx idx {}), b={}: expected pinx_written={:#04X}, got {:#04X}",
                mnemonic, a, pinx_idx, b, expected_pinx, post.pinx_window[pinx_idx]
            )));
        }
        if pre.io_window[a] != post.io_window[a] {
            return Err(PropFailure::new_owned(format!(
                "{} A={} (PINx): io_regs must be unchanged (write diverted), \
                 pre={:#04X}, post={:#04X}",
                mnemonic, a, pre.io_window[a], post.io_window[a]
            )));
        }
    } else {
        let expected = if is_set {
            pre_byte | mask
        } else {
            pre_byte & !mask
        };
        if post.io_window[a] != expected {
            return Err(PropFailure::new_owned(format!(
                "{} A={:#04X}, b={}: pre.io={:#04X}, expected post.io={:#04X}, got {:#04X}",
                mnemonic, a, b, pre_byte, expected, post.io_window[a]
            )));
        }
    }

    // Other I/O bytes unchanged.
    for i in 0..pre.io_window.len() {
        if i == a {
            continue;
        }
        if pre.io_window[i] != post.io_window[i] {
            return Err(PropFailure::new_owned(format!(
                "CBI/SBI collateral I/O change at A=0x{:02X}: pre={:#04X}, post={:#04X}",
                i, pre.io_window[i], post.io_window[i]
            )));
        }
    }
    Ok(())
}

// =============================== CBI ===============================

fn prop_cbi_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_cbi_sbi_result(pre, post, ops, false)
}

const AVR_CBI_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "io[A] ← io[A] & ~(1<<b); other I/O bytes unchanged",
        check: PropertyCheck::Custom(prop_cbi_result),
    },
    Property {
        name: "all GPRs (r0..r31) unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_all_gprs_unchanged),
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

pub const AVR_CBI: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR CBI A, b",
    encoding: Encoding {
        base: 0x0000_9800,
        width: 2,
        operand_fields: AVR_CBI_SBI_FIELDS,
    },
    operands: AVR_CBI_SBI_OPERANDS,
    setup: setup_avr_cbi,
    execute: avr_execute_io,
    properties: AVR_CBI_PROPERTIES,
};

// =============================== SBI ===============================

fn prop_sbi_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_cbi_sbi_result(pre, post, ops, true)
}

const AVR_SBI_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "io[A] ← io[A] | (1<<b); other I/O bytes unchanged",
        check: PropertyCheck::Custom(prop_sbi_result),
    },
    Property {
        name: "all GPRs (r0..r31) unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_all_gprs_unchanged),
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

pub const AVR_SBI: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR SBI A, b",
    encoding: Encoding {
        base: 0x0000_9A00,
        width: 2,
        operand_fields: AVR_CBI_SBI_FIELDS,
    },
    operands: AVR_CBI_SBI_OPERANDS,
    setup: setup_avr_sbi,
    execute: avr_execute_io,
    properties: AVR_SBI_PROPERTIES,
};
