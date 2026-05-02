use super::*;

// ---------------------------------------------------------------------------
// AVR `AND Rd, Rr` — Phase S-2 Step 3 logic sibling, first "V cleared"
// spec on AVR.
// ---------------------------------------------------------------------------
//
// Encoding: `0010 00rd dddd rrrr` → 0x2000 base. Split field for `r`
// (same as ADD/SUB).
//
// Per ATmega328P datasheet §6.4.6:
//   Rd ← Rd & Rr
//   S = N XOR V    (with V = 0, so S = N)
//   V = 0          (always cleared)
//   N = R7
//   Z = (R == 0)
//   C unchanged
//   H unchanged
//
// The "V = 0 always" and "C / H unchanged" properties stress a
// different predicate shape than the arithmetic specs (ADD/SUB): one
// flag is forced to a constant, two are preserved from pre-state, and
// two are derived from the result. First AVR spec with a `const 0`
// property.

/// Setup wrapper for AVR `AND Rd, Rr`. See [`avr_setup_rd_rr`] for the
/// shared assembly logic.
fn setup_avr_and(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr(state, ops, 0x2000);
}

fn prop_and_flag_s(
    _pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    // With V = 0, S = N XOR V = N. Check the N XOR V invariant (which
    // reduces to S == N) rather than hardcoding S == N so this stays
    // consistent with the generic rule.
    let expected_s = post.cpu.flag(SREG_N) ^ post.cpu.flag(SREG_V);
    if post.cpu.flag(SREG_S) == expected_s {
        Ok(())
    } else {
        Err(PropFailure::new("AVR AND S flag mismatch (S != N XOR V)"))
    }
}

const AVR_AND_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd & Rr",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                (pre.cpu.r[d] & pre.cpu.r[r]) as u64
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let result = pre.cpu.r[d] & pre.cpu.r[r];
                let (n, _) = nz_u8(result);
                n
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let result = pre.cpu.r[d] & pre.cpu.r[r];
                let (_, z) = nz_u8(result);
                z
            },
        },
    },
    Property {
        name: "V flag cleared (= 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |_pre: &AvrTestState, _ops: &[u64]| false,
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_and_flag_s),
    },
    Property {
        name: "C flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_C),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// ATmega328P `AND Rd, Rr` specification.
pub const AVR_AND: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR AND (Rd, Rr)",
    encoding: Encoding {
        base: 0x0000_2000,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_RD_RR_OPERANDS,
    setup: setup_avr_and,
    execute: avr_execute_rd_rr,
    properties: AVR_AND_PROPERTIES,
};

// ---------------------------------------------------------------------------
// AVR `EOR Rd, Rr` — Phase S-2 Step 5 (logic sibling of AND)
// ---------------------------------------------------------------------------
//
// Encoding: `0010 01rd dddd rrrr` → 0x2400 base. Same split-field
// layout and flag semantics as AND: N/Z from result, V=0, S=N^V,
// C/H unchanged. The only difference is the operator (XOR) and base.

/// Setup wrapper for AVR `EOR Rd, Rr`. See [`avr_setup_rd_rr`].
fn setup_avr_eor(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr(state, ops, 0x2400);
}

fn prop_eor_flag_s(
    _pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected_s = post.cpu.flag(SREG_N) ^ post.cpu.flag(SREG_V);
    if post.cpu.flag(SREG_S) == expected_s {
        Ok(())
    } else {
        Err(PropFailure::new("AVR EOR S flag mismatch (S != N XOR V)"))
    }
}

const AVR_EOR_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd ^ Rr",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                (pre.cpu.r[d] ^ pre.cpu.r[r]) as u64
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let result = pre.cpu.r[d] ^ pre.cpu.r[r];
                let (n, _) = nz_u8(result);
                n
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let result = pre.cpu.r[d] ^ pre.cpu.r[r];
                let (_, z) = nz_u8(result);
                z
            },
        },
    },
    Property {
        name: "V flag cleared (= 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |_pre: &AvrTestState, _ops: &[u64]| false,
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_eor_flag_s),
    },
    Property {
        name: "C flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_C),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// ATmega328P `EOR Rd, Rr` specification.
pub const AVR_EOR: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR EOR (Rd, Rr)",
    encoding: Encoding {
        base: 0x0000_2400,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_RD_RR_OPERANDS,
    setup: setup_avr_eor,
    execute: avr_execute_rd_rr,
    properties: AVR_EOR_PROPERTIES,
};

// ---------------------------------------------------------------------------
// AVR `OR Rd, Rr` — Phase S-2 Step 5 (logic sibling of AND)
// ---------------------------------------------------------------------------
//
// Encoding: `0010 10rd dddd rrrr` → 0x2800 base. Same flag semantics
// as AND/EOR.

/// Setup wrapper for AVR `OR Rd, Rr`. See [`avr_setup_rd_rr`].
fn setup_avr_or(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr(state, ops, 0x2800);
}

fn prop_or_flag_s(
    _pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected_s = post.cpu.flag(SREG_N) ^ post.cpu.flag(SREG_V);
    if post.cpu.flag(SREG_S) == expected_s {
        Ok(())
    } else {
        Err(PropFailure::new("AVR OR S flag mismatch (S != N XOR V)"))
    }
}

const AVR_OR_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd | Rr",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                (pre.cpu.r[d] | pre.cpu.r[r]) as u64
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let result = pre.cpu.r[d] | pre.cpu.r[r];
                let (n, _) = nz_u8(result);
                n
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let r = ops[1] as usize;
                let result = pre.cpu.r[d] | pre.cpu.r[r];
                let (_, z) = nz_u8(result);
                z
            },
        },
    },
    Property {
        name: "V flag cleared (= 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |_pre: &AvrTestState, _ops: &[u64]| false,
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_or_flag_s),
    },
    Property {
        name: "C flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_C),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// ATmega328P `OR Rd, Rr` specification.
pub const AVR_OR: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR OR (Rd, Rr)",
    encoding: Encoding {
        base: 0x0000_2800,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_RD_RR_OPERANDS,
    setup: setup_avr_or,
    execute: avr_execute_rd_rr,
    properties: AVR_OR_PROPERTIES,
};
