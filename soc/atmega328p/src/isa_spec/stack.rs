use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 39 — AVR PUSH / POP (2 specs)
// ---------------------------------------------------------------------------
//
// First AVR specs to mutate SP. PUSH writes at pre.SP and decrements;
// POP increments and reads at the new SP. Setup places pre.SP inside
// the 128-byte sram_window so the addressed byte is observable in the
// `AvrTestState::sram_window` slice.

// =============================== Helpers ===============================

/// All GPRs except `r[ops[0]]` are unchanged. POP only writes one
/// register; this property catches accidental clobbering of other
/// registers.
pub(super) fn prop_avr_all_gprs_unchanged_except_op0(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let target = ops[0] as usize;
    for i in 0..32 {
        if i == target {
            continue;
        }
        if pre.cpu.r[i] != post.cpu.r[i] {
            return Err(PropFailure::new_owned(format!(
                "POP must not modify r[{}] (only r[d] = r[{}]) — pre={:#04X}, post={:#04X}",
                i, target, pre.cpu.r[i], post.cpu.r[i]
            )));
        }
    }
    Ok(())
}

/// SRAM window unchanged. Used by POP, which only reads memory.
fn prop_sram_window_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.sram_window == post.sram_window {
        Ok(())
    } else {
        Err(PropFailure::new(
            "POP must not modify SRAM (read-only memory access)",
        ))
    }
}

// =============================== PUSH ===============================

fn prop_push_mem_write(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_st_result(pre, post, ops, pre.cpu.sp)
}

fn prop_push_sp_decrement(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.sp.wrapping_sub(1);
    if post.cpu.sp == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "PUSH: post.SP={:#06X}, expected pre.SP - 1 = {:#06X}",
            post.cpu.sp, expected
        )))
    }
}

const AVR_PUSH_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "MEM[pre.SP] == pre.Rr (and other SRAM bytes unchanged)",
        check: PropertyCheck::Custom(prop_push_mem_write),
    },
    Property {
        name: "SP decremented by 1 (post.SP == pre.SP - 1)",
        check: PropertyCheck::Custom(prop_push_sp_decrement),
    },
    Property {
        name: "Rr unchanged",
        check: PropertyCheck::Custom(prop_stx_rr_unchanged),
    },
    Property {
        name: "all other GPRs unchanged",
        check: PropertyCheck::Custom(prop_avr_all_gprs_unchanged_except_op0),
    },
    Property {
        name: "all SREG bits unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_sreg_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

avr_stack_spec!(AVR_PUSH, "AVR PUSH Rr", 0x920F, AVR_PUSH_PROPERTIES);

// =============================== POP ===============================

fn prop_pop_sp_increment(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.sp.wrapping_add(1);
    if post.cpu.sp == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "POP: post.SP={:#06X}, expected pre.SP + 1 = {:#06X}",
            post.cpu.sp, expected
        )))
    }
}

const AVR_POP_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == MEM[pre.SP + 1]",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, _ops: &[u64]| {
                let addr = pre.cpu.sp.wrapping_add(1);
                let offset = (addr - pre.sram_window_base) as usize;
                pre.sram_window[offset] as u64
            },
        },
    },
    Property {
        name: "SP incremented by 1 (post.SP == pre.SP + 1)",
        check: PropertyCheck::Custom(prop_pop_sp_increment),
    },
    Property {
        name: "all other GPRs unchanged",
        check: PropertyCheck::Custom(prop_avr_all_gprs_unchanged_except_op0),
    },
    Property {
        name: "SRAM unchanged (POP is read-only)",
        check: PropertyCheck::Custom(prop_sram_window_unchanged),
    },
    Property {
        name: "all SREG bits unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_sreg_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

avr_stack_spec!(AVR_POP, "AVR POP Rd", 0x900F, AVR_POP_PROPERTIES);
