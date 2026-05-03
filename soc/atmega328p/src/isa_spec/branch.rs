use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 34 — AVR conditional branch family (BRBS / BRBC)
// ---------------------------------------------------------------------------
//
// Two specs cover all 16 named conditional branches via aliasing on
// the 3-bit SREG bit selector `s`:
//
// | Mnemonic family | Base   | Predicate           | Aliases             |
// |-----------------|--------|---------------------|---------------------|
// | BRBS s, k       | 0xF000 | take if SREG[s] == 1| BREQ(1) BRCS(0)     |
// |                 |        |                     | BRMI(2) BRVS(3)     |
// |                 |        |                     | BRLT(4) BRHS(5)     |
// |                 |        |                     | BRTS(6) BRIE(7)     |
// |                 |        |                     | BRLO(0)             |
// | BRBC s, k       | 0xF400 | take if SREG[s] == 0| BRNE(1) BRCC(0)     |
// |                 |        |                     | BRPL(2) BRVC(3)     |
// |                 |        |                     | BRGE(4) BRHC(5)     |
// |                 |        |                     | BRTC(6) BRID(7)     |
// |                 |        |                     | BRSH(0)             |
//
// Sweeping `s ∈ 0..7` and the 7-bit signed `k` covers every alias
// implicitly — they all share the BRBS/BRBC bit pattern with `s`
// fixed by the assembler. No aliases need their own spec.
//
// Neither instruction modifies any GPR, SREG, or SP. The only
// observable post-state change is PC; the property helper
// [`brb_expected_pc`] mirrors the executor's signed-add-with-cast
// formula for both taken and not-taken cases.

// =============================== BRBS ===============================
//
// `cpu.pc += 1; if SREG[s] then cpu.pc += k`. After execute, post.pc =
// pre.pc + 1 + (taken ? k_signed : 0).

fn prop_brbs_pc(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let s = ops[0] as u8;
    let taken = pre.cpu.flag(s);
    let expected = brb_expected_pc(pre, ops, taken);
    if post.cpu.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "BRBS PC mismatch (s={}, k={}, taken={}): expected {}, got {}",
            s,
            brb_signed_k(ops),
            taken,
            expected,
            post.cpu.pc
        )))
    }
}

const AVR_BRBS_PROPERTIES: &[Property<AvrTestState>] = &[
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
        name: "PC advance matches taken (SREG[s] == 1) vs offset",
        check: PropertyCheck::Custom(prop_brbs_pc),
    },
];

avr_brb_spec!(AVR_BRBS, "AVR BRBS s, k", 0xF000, AVR_BRBS_PROPERTIES);

// =============================== BRBC ===============================
//
// Predicate inverted from BRBS: take iff `SREG[s] == 0`.

fn prop_brbc_pc(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let s = ops[0] as u8;
    let taken = !pre.cpu.flag(s);
    let expected = brb_expected_pc(pre, ops, taken);
    if post.cpu.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "BRBC PC mismatch (s={}, k={}, taken={}): expected {}, got {}",
            s,
            brb_signed_k(ops),
            taken,
            expected,
            post.cpu.pc
        )))
    }
}

const AVR_BRBC_PROPERTIES: &[Property<AvrTestState>] = &[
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
        name: "PC advance matches taken (SREG[s] == 0) vs offset",
        check: PropertyCheck::Custom(prop_brbc_pc),
    },
];

avr_brb_spec!(AVR_BRBC, "AVR BRBC s, k", 0xF400, AVR_BRBC_PROPERTIES);

// ---------------------------------------------------------------------------
// Phase S-2 Step 40 — AVR unconditional relative branch / call (2 specs)
// ---------------------------------------------------------------------------
//
// RJMP k    (0xC000 | k):  PC ← PC + 1 + signed_k
// RCALL k   (0xD000 | k):  push (PC + 1) high-byte-first; SP -= 2;
//                            PC ← PC + 1 + signed_k
//
// `k` is a 12-bit signed offset.

// =============================== RJMP ===============================

fn prop_rjmp_pc(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let signed_k = rel12_signed_k(ops);
    let expected = (pre.cpu.pc as i32).wrapping_add(1 + signed_k) as u32;
    if post.cpu.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "RJMP PC mismatch (k={}): expected {:#010X}, got {:#010X}",
            signed_k, expected, post.cpu.pc
        )))
    }
}

const AVR_RJMP_PROPERTIES: &[Property<AvrTestState>] = &[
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
        name: "PC ← pre.PC + 1 + signed(k)",
        check: PropertyCheck::Custom(prop_rjmp_pc),
    },
];

pub const AVR_RJMP: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR RJMP k",
    encoding: Encoding {
        base: 0x0000_C000,
        width: 2,
        operand_fields: AVR_REL_FIELDS,
    },
    operands: AVR_RJMP_OPERANDS,
    setup: setup_avr_rjmp,
    execute: avr_execute_rd_rr,
    properties: AVR_RJMP_PROPERTIES,
};

// =============================== RCALL ===============================

fn prop_rcall_pc(pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let signed_k = rel12_signed_k(ops);
    let expected = (pre.cpu.pc as i32).wrapping_add(1 + signed_k) as u32;
    if post.cpu.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "RCALL PC mismatch (k={}): expected {:#010X}, got {:#010X}",
            signed_k, expected, post.cpu.pc
        )))
    }
}

fn prop_rcall_sp(pre: &AvrTestState, post: &AvrTestState, _ops: &[u64]) -> Result<(), PropFailure> {
    let expected = pre.cpu.sp.wrapping_sub(2);
    if post.cpu.sp == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "RCALL SP mismatch: expected pre.SP - 2 = {:#06X}, got {:#06X}",
            expected, post.cpu.sp
        )))
    }
}

/// Verifies the two pushed bytes (high@pre.SP, low@pre.SP - 1) match
/// the post-advance return PC, and every other window byte is
/// unchanged.
fn prop_rcall_memory(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    // Inside the executor, `cpu.pc` was already advanced by 1 word
    // before the RCALL handler ran — that is the value pushed.
    let ret = pre.cpu.pc.wrapping_add(1) as u16;
    let high = (ret >> 8) as u8;
    let low = ret as u8;

    let pre_sp = pre.cpu.sp;
    let high_offset = pre_sp.wrapping_sub(pre.sram_window_base) as usize;
    let low_offset = high_offset.wrapping_sub(1);

    if post.sram_window[high_offset] != high {
        return Err(PropFailure::new_owned(format!(
            "RCALL high byte mismatch at MEM[pre.SP] ({:#06X}): expected {:#04X}, got {:#04X}",
            pre_sp, high, post.sram_window[high_offset]
        )));
    }
    if post.sram_window[low_offset] != low {
        return Err(PropFailure::new_owned(format!(
            "RCALL low byte mismatch at MEM[pre.SP - 1] ({:#06X}): expected {:#04X}, got {:#04X}",
            pre_sp.wrapping_sub(1),
            low,
            post.sram_window[low_offset]
        )));
    }
    for i in 0..pre.sram_window.len() {
        if i == high_offset || i == low_offset {
            continue;
        }
        if pre.sram_window[i] != post.sram_window[i] {
            return Err(PropFailure::new_owned(format!(
                "RCALL collateral SRAM change at offset {}: pre={:#04X}, post={:#04X}",
                i, pre.sram_window[i], post.sram_window[i]
            )));
        }
    }
    Ok(())
}

const AVR_RCALL_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "PC ← pre.PC + 1 + signed(k)",
        check: PropertyCheck::Custom(prop_rcall_pc),
    },
    Property {
        name: "SP ← pre.SP - 2",
        check: PropertyCheck::Custom(prop_rcall_sp),
    },
    Property {
        name: "MEM[pre.SP] / [pre.SP - 1] = high/low(pre.PC + 1); other SRAM unchanged",
        check: PropertyCheck::Custom(prop_rcall_memory),
    },
    Property {
        name: "all GPRs (r0..r31) unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_all_gprs_unchanged),
    },
    Property {
        name: "all SREG bits unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_sreg_unchanged),
    },
];

pub const AVR_RCALL: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR RCALL k",
    encoding: Encoding {
        base: 0x0000_D000,
        width: 2,
        operand_fields: AVR_REL_FIELDS,
    },
    operands: AVR_RCALL_OPERANDS,
    setup: setup_avr_rcall,
    execute: avr_execute_pointer,
    properties: AVR_RCALL_PROPERTIES,
};
