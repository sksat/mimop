use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 32 — AVR conditional-skip family (CPSE / SBRC / SBRS)
// ---------------------------------------------------------------------------
//
// All three execute the *same* skeleton:
//
//   1. Evaluate a per-instruction predicate over pre-state.
//   2. If true → advance PC past *both* the skip instruction (1 word)
//      and the next instruction (1 or 2 words).
//   3. If false → advance PC past the skip instruction only (1 word).
//
// They never write a register and never touch SREG. The only observable
// post-state change is PC.
//
// SBIC / SBIS (I/O port skip) are deferred — they need MMIO setup and
// will reuse [`avr_execute_skip`] but with a different setup helper.

// =============================== CPSE ===============================
//
// Encoding: `0001 00rd dddd rrrr` → 0x1000 base. Same Rd/Rr split-field
// layout as ADD/SUB/AND etc. Predicate: `pre.r[d] == pre.r[r]`.

fn prop_cpse_pc(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let r = ops[1] as usize;
    let taken = pre.cpu.r[d] == pre.cpu.r[r];
    check_skip_pc(pre, post, ops, 4, taken)
}

const AVR_CPSE_PROPERTIES: &[Property<AvrTestState>] = &[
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
        name: "PC advance matches taken vs next-instruction width",
        check: PropertyCheck::Custom(prop_cpse_pc),
    },
];

pub const AVR_CPSE: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR CPSE Rd, Rr",
    encoding: Encoding {
        base: 0x0000_1000,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_CPSE_OPERANDS,
    setup: setup_avr_cpse,
    execute: avr_execute_skip,
    properties: AVR_CPSE_PROPERTIES,
};

// =============================== SBRC ===============================
//
// Encoding: `1111 110r rrrr 0bbb` → 0xFC00 base. Predicate:
// `pre.r[r] & (1 << b) == 0` (Skip if Bit in Register *Cleared*).

fn prop_sbrc_pc(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let r = ops[0] as usize;
    let b = ops[1] as u8;
    let taken = pre.cpu.r[r] & (1 << b) == 0;
    check_skip_pc(pre, post, ops, 3, taken)
}

const AVR_SBRC_PROPERTIES: &[Property<AvrTestState>] = &[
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
        name: "PC advance matches taken (Rr[b] == 0) vs next-insn width",
        check: PropertyCheck::Custom(prop_sbrc_pc),
    },
];

pub const AVR_SBRC: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR SBRC Rr, b",
    encoding: Encoding {
        base: 0x0000_FC00,
        width: 2,
        operand_fields: AVR_SBR_FIELDS,
    },
    operands: AVR_SBR_OPERANDS,
    setup: setup_avr_sbr::<0xFC00>,
    execute: avr_execute_skip,
    properties: AVR_SBRC_PROPERTIES,
};

// =============================== SBRS ===============================
//
// Encoding: `1111 111r rrrr 0bbb` → 0xFE00 base. Predicate:
// `pre.r[r] & (1 << b) != 0` (Skip if Bit in Register *Set*).

fn prop_sbrs_pc(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let r = ops[0] as usize;
    let b = ops[1] as u8;
    let taken = pre.cpu.r[r] & (1 << b) != 0;
    check_skip_pc(pre, post, ops, 3, taken)
}

const AVR_SBRS_PROPERTIES: &[Property<AvrTestState>] = &[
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
        name: "PC advance matches taken (Rr[b] == 1) vs next-insn width",
        check: PropertyCheck::Custom(prop_sbrs_pc),
    },
];

pub const AVR_SBRS: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR SBRS Rr, b",
    encoding: Encoding {
        base: 0x0000_FE00,
        width: 2,
        operand_fields: AVR_SBR_FIELDS,
    },
    operands: AVR_SBR_OPERANDS,
    setup: setup_avr_sbr::<0xFE00>,
    execute: avr_execute_skip,
    properties: AVR_SBRS_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 47 — AVR SBIC / SBIS (skip if I/O bit clear/set)
// ---------------------------------------------------------------------------
//
// SBIC A, b   (0x9900 | a<<3 | b)   skip next if io[A][b] == 0
// SBIS A, b   (0x9B00 | a<<3 | b)   skip next if io[A][b] == 1
//
// Final piece of the skip family. Combines Step 32's skip framework
// (next-instruction-width-dependent PC advance) with Step 45's I/O
// framework (`io_window` pre-load + `avr_execute_io_skip` adapter).
//
// `b` is encoded at bits[2:0]; `a` is at bits[7:3] — same layout as
// CBI/SBI, so the existing AVR_CBI_SBI_FIELDS is reused. Operand
// bound `a ∈ 0..=31` is unrestricted: the read path goes through
// `bus.read8` which is not intercepted (PINx writes are intercepted,
// reads aren't), so every A is well-defined.

// =============================== SBIC ===============================

fn prop_sbic_pc(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let a = ops[0] as usize;
    let b = ops[1] as u8;
    let taken = (pre.io_window[a] & (1 << b)) == 0;
    check_skip_pc(pre, post, ops, 3, taken)
}

const AVR_SBIC_PROPERTIES: &[Property<AvrTestState>] = &[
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
        name: "I/O window unchanged (SBIC is read-only)",
        check: PropertyCheck::Custom(prop_sbic_sbis_io_unchanged),
    },
    Property {
        name: "PC advance matches taken (io[A][b] == 0) vs next-insn width",
        check: PropertyCheck::Custom(prop_sbic_pc),
    },
];

pub const AVR_SBIC: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR SBIC A, b",
    encoding: Encoding {
        base: 0x0000_9900,
        width: 2,
        operand_fields: AVR_CBI_SBI_FIELDS,
    },
    operands: AVR_SBIC_SBIS_OPERANDS,
    setup: setup_avr_sbic,
    execute: avr_execute_io_skip,
    properties: AVR_SBIC_PROPERTIES,
};

// =============================== SBIS ===============================

fn prop_sbis_pc(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let a = ops[0] as usize;
    let b = ops[1] as u8;
    let taken = (pre.io_window[a] & (1 << b)) != 0;
    check_skip_pc(pre, post, ops, 3, taken)
}

/// Shared with SBIC — neither writes I/O.
fn prop_sbic_sbis_io_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.io_window == post.io_window {
        Ok(())
    } else {
        Err(PropFailure::new(
            "SBIC/SBIS must not modify any I/O register (read-only access)",
        ))
    }
}

const AVR_SBIS_PROPERTIES: &[Property<AvrTestState>] = &[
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
        name: "I/O window unchanged (SBIS is read-only)",
        check: PropertyCheck::Custom(prop_sbic_sbis_io_unchanged),
    },
    Property {
        name: "PC advance matches taken (io[A][b] == 1) vs next-insn width",
        check: PropertyCheck::Custom(prop_sbis_pc),
    },
];

pub const AVR_SBIS: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR SBIS A, b",
    encoding: Encoding {
        base: 0x0000_9B00,
        width: 2,
        operand_fields: AVR_CBI_SBI_FIELDS,
    },
    operands: AVR_SBIC_SBIS_OPERANDS,
    setup: setup_avr_sbis,
    execute: avr_execute_io_skip,
    properties: AVR_SBIS_PROPERTIES,
};
