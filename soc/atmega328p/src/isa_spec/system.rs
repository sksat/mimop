use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 29 — AVR system instructions (NOP / SLEEP / BREAK / WDR)
// ---------------------------------------------------------------------------
//
// Four single-word, no-operand instructions that the RP2040 emulator
// treats as NOPs (no observable side effect):
//
// | Mnemonic | Word   | Architectural effect (deferred)        |
// |----------|--------|----------------------------------------|
// | NOP      | 0x0000 | none                                   |
// | SLEEP    | 0x9588 | enter sleep mode (placeholder NOP)     |
// | WDR      | 0x95A8 | reset watchdog (placeholder NOP)       |
// | BREAK    | 0x9598 | debug break (placeholder NOP)          |
//
// Like the RP2040 system_hint module, these specs bless the *current*
// implementation (single-cycle no-op) rather than the architectural
// behavior. The expected RP2040-style "deferred until proper impl"
// note doesn't apply here because none of the AVR sleep/watchdog/
// debug paths affect register or flag state in any plausible
// implementation — `r0..r31` and `SREG` are untouched in all forms.
// What might change later is timing (sleep duration, watchdog
// reset). The spec captures only register/flag/PC invariants, which
// a future timing-aware implementation would still satisfy.
//
// ## Operand-driven coverage
//
// Without env operands, every test would start with the default
// `AvrTestState` (all GPRs = 0, SREG = 0). That collapses the
// "preserves *" properties into trivially-passing `false → false`
// checks. Each spec carries:
//   - `seed_salt` (u32): deterministically drives `r0..r31` per index
//   - `init_sreg` (u8): seeds all 8 SREG bits
//
// 256 cases × random salt × random sreg gives full polarity coverage
// for SREG (random over [0, 256)) and broad GPR coverage.

const SYS_OP_SEED_SALT: usize = 0;
const SYS_OP_INIT_SREG: usize = 1;

const AVR_SYS_FIELDS: &[OperandField] = &[];

const AVR_SYS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "seed_salt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_sreg",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

fn prop_avr_all_regs_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.r != post.cpu.r {
        Err(PropFailure::new(
            "AVR system instruction must not modify any GPR (r0..r31)",
        ))
    } else {
        Ok(())
    }
}

fn prop_avr_sreg_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.sreg == post.cpu.sreg {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AVR system instruction must not modify any SREG bit",
        ))
    }
}

fn prop_avr_sp_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.cpu.sp == post.cpu.sp {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AVR system instruction must not modify SP",
        ))
    }
}

const AVR_SYS_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "all GPRs (r0..r31) unchanged",
        check: PropertyCheck::Custom(prop_avr_all_regs_unchanged),
    },
    Property {
        name: "all SREG bits unchanged",
        check: PropertyCheck::Custom(prop_avr_sreg_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_avr_sp_unchanged),
    },
    Property {
        name: "PC advances by 1 word (2 bytes)",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// Setup wrapper: writes the given encoded word to flash[0..2] then
/// delegates to the common operand-seeded setup.
fn setup_avr_sys_with_word(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64], word: u16) {
    state.flash[0..2].copy_from_slice(&word.to_le_bytes());
    let salt = ops[SYS_OP_SEED_SALT] as u32;
    let init_sreg = ops[SYS_OP_INIT_SREG] as u8;
    state.cpu.pc = 0;
    for i in 0u8..32 {
        state.cpu.r[i as usize] = derive_avr_reg_byte(salt, i);
    }
    state.cpu.sreg = init_sreg;
}

fn setup_avr_nop(state: &mut AvrTestState, bus: &mut MockBus, ops: &[u64]) {
    setup_avr_sys_with_word(state, bus, ops, 0x0000);
}

fn setup_avr_sleep(state: &mut AvrTestState, bus: &mut MockBus, ops: &[u64]) {
    setup_avr_sys_with_word(state, bus, ops, 0x9588);
}

fn setup_avr_wdr(state: &mut AvrTestState, bus: &mut MockBus, ops: &[u64]) {
    setup_avr_sys_with_word(state, bus, ops, 0x95A8);
}

fn setup_avr_break(state: &mut AvrTestState, bus: &mut MockBus, ops: &[u64]) {
    setup_avr_sys_with_word(state, bus, ops, 0x9598);
}

// Note: encoding.base is 0 because the runner's assembler OR-s the
// operand bits into base — but these specs have no encoded operands
// (operand_fields is empty), so the assembled word is just `base`.
// The setup wrappers above hand-write the actual instruction word
// into flash. We use `base = <word>` here to keep the spec_validator
// happy and match the executor's first-word fetch.

pub const AVR_NOP: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR NOP",
    encoding: Encoding {
        base: 0x0000_0000,
        width: 2,
        operand_fields: AVR_SYS_FIELDS,
    },
    operands: AVR_SYS_OPERANDS,
    setup: setup_avr_nop,
    execute: avr_execute_rd_rr,
    properties: AVR_SYS_PROPERTIES,
};

pub const AVR_SLEEP: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR SLEEP",
    encoding: Encoding {
        base: 0x0000_9588,
        width: 2,
        operand_fields: AVR_SYS_FIELDS,
    },
    operands: AVR_SYS_OPERANDS,
    setup: setup_avr_sleep,
    execute: avr_execute_rd_rr,
    properties: AVR_SYS_PROPERTIES,
};

pub const AVR_WDR: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR WDR",
    encoding: Encoding {
        base: 0x0000_95A8,
        width: 2,
        operand_fields: AVR_SYS_FIELDS,
    },
    operands: AVR_SYS_OPERANDS,
    setup: setup_avr_wdr,
    execute: avr_execute_rd_rr,
    properties: AVR_SYS_PROPERTIES,
};

pub const AVR_BREAK: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR BREAK",
    encoding: Encoding {
        base: 0x0000_9598,
        width: 2,
        operand_fields: AVR_SYS_FIELDS,
    },
    operands: AVR_SYS_OPERANDS,
    setup: setup_avr_break,
    execute: avr_execute_rd_rr,
    properties: AVR_SYS_PROPERTIES,
};
