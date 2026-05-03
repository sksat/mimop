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

// ATmega328P `MOV Rd, Rr` specification.
avr_rd_rr_spec!(AVR_MOV, "AVR MOV (Rd, Rr)", 0x2C00, AVR_MOV_PROPERTIES);

// ---------------------------------------------------------------------------
// Phase S-2 Step 43 — AVR MOVW Rd+1:Rd, Rr+1:Rr
// ---------------------------------------------------------------------------
//
// Encoding `0000 0001 dddd rrrr`. Both d and r are 4-bit encoded
// register-pair indices; actual register = 2 × encoded (so pairs are
// always even-aligned). MOVW copies both bytes of the pair atomically.
// No flag effects.

fn prop_movw_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = movw_dst_reg(ops);
    let r = movw_src_reg(ops);
    let expected = pre.cpu.reg_pair(r);
    if post.cpu.reg_pair(d) == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "MOVW r{}r{} = r{}r{}: expected {:#06X}, got {:#06X}",
            d + 1,
            d,
            r + 1,
            r,
            expected,
            post.cpu.reg_pair(d)
        )))
    }
}

/// All GPRs except those touched by MOVW (R[2*d], R[2*d+1]) are
/// unchanged. When d_raw == r_raw (aliasing), the dst pair *is* the
/// src pair and a self-copy results in no observable change — pre.r
/// already equals init_src on both sides because setup writes init_dst
/// then init_src to the same pair.
fn prop_movw_other_regs_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = movw_dst_reg(ops) as usize;
    for i in 0..32 {
        if i == d || i == d + 1 {
            continue;
        }
        if pre.cpu.r[i] != post.cpu.r[i] {
            return Err(PropFailure::new_owned(format!(
                "MOVW must not modify r{} (only the dst pair r{}r{})",
                i,
                d + 1,
                d
            )));
        }
    }
    Ok(())
}

const AVR_MOVW_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "dst pair ← src pair",
        check: PropertyCheck::Custom(prop_movw_result),
    },
    Property {
        name: "all other GPRs unchanged",
        check: PropertyCheck::Custom(prop_movw_other_regs_unchanged),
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

pub const AVR_MOVW: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR MOVW Rd+1:Rd, Rr+1:Rr",
    encoding: Encoding {
        base: 0x0000_0100,
        width: 2,
        operand_fields: AVR_MOVW_FIELDS,
    },
    operands: AVR_MOVW_OPERANDS,
    setup: setup_avr_movw,
    execute: avr_execute_rd_rr,
    properties: AVR_MOVW_PROPERTIES,
};
