use super::*;

// ---------------------------------------------------------------------------
// AVR `MOV Rd, Rr` — Phase S-2 Step 6 (register copy, no flag effect)
// ---------------------------------------------------------------------------
//
// Encoding: `0010 11rd dddd rrrr` → 0x2C00 base. Operation: `Rd ← Rr`.
// **No SREG flag is touched** — this is the first AVR spec with a
// whole-SREG "unchanged" property. The property shape is a single
// equality check on the entire SREG byte rather than 8 per-flag
// properties, matching the datasheet's concise "flags: not affected"
// specification.

fn setup_avr_mov(state: &mut AvrTestState, _bus: &mut MockBus, ops: &[u64]) {
    avr_setup_rd_rr(state, ops, 0x2C00);
}

fn prop_mov_sreg_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.cpu.sreg == pre.cpu.sreg {
        Ok(())
    } else {
        Err(PropFailure::new(
            "AVR MOV modified SREG (all 8 flags must be unchanged)",
        ))
    }
}

const AVR_MOV_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == pre.Rr",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let r = ops[1] as usize;
                pre.cpu.r[r] as u64
            },
        },
    },
    Property {
        name: "SREG entirely unchanged (all 8 flags)",
        check: PropertyCheck::Custom(prop_mov_sreg_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// ATmega328P `MOV Rd, Rr` specification.
pub const AVR_MOV: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR MOV (Rd, Rr)",
    encoding: Encoding {
        base: 0x0000_2C00,
        width: 2,
        operand_fields: AVR_RD_RR_FIELDS,
    },
    operands: AVR_RD_RR_OPERANDS,
    setup: setup_avr_mov,
    execute: avr_execute_rd_rr,
    properties: AVR_MOV_PROPERTIES,
};
