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

// ---------------------------------------------------------------------------
// Phase S-2 Step 41 — AVR no-operand control flow (4 specs)
// ---------------------------------------------------------------------------
//
// RET / RETI / IJMP / ICALL — see mod.rs for encoding overview.

// =============================== Helpers ===============================

/// Verify SRAM window unchanged. Used by IJMP / RET / RETI which
/// don't write memory.
fn prop_branch_sram_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.sram_window == post.sram_window {
        Ok(())
    } else {
        Err(PropFailure::new(
            "control-flow instruction must not modify SRAM",
        ))
    }
}

// =============================== RET ===============================

fn prop_ret_pc(pre: &AvrTestState, post: &AvrTestState, _ops: &[u64]) -> Result<(), PropFailure> {
    let lo_offset = pre
        .cpu
        .sp
        .wrapping_add(1)
        .wrapping_sub(pre.sram_window_base) as usize;
    let hi_offset = pre
        .cpu
        .sp
        .wrapping_add(2)
        .wrapping_sub(pre.sram_window_base) as usize;
    let lo = pre.sram_window[lo_offset] as u32;
    let hi = pre.sram_window[hi_offset] as u32;
    let expected = (hi << 8) | lo;
    if post.cpu.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "RET PC mismatch: expected (hi << 8 | lo) = {:#06X}, got {:#010X}",
            expected, post.cpu.pc
        )))
    }
}

fn prop_ret_sp(pre: &AvrTestState, post: &AvrTestState, _ops: &[u64]) -> Result<(), PropFailure> {
    let expected = pre.cpu.sp.wrapping_add(2);
    if post.cpu.sp == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "RET SP mismatch: expected pre.SP + 2 = {:#06X}, got {:#06X}",
            expected, post.cpu.sp
        )))
    }
}

const AVR_RET_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "PC ← (MEM[SP+2] << 8) | MEM[SP+1]",
        check: PropertyCheck::Custom(prop_ret_pc),
    },
    Property {
        name: "SP ← pre.SP + 2",
        check: PropertyCheck::Custom(prop_ret_sp),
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
        name: "SRAM unchanged (RET reads only)",
        check: PropertyCheck::Custom(prop_branch_sram_unchanged),
    },
];

pub const AVR_RET: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR RET",
    encoding: Encoding {
        base: 0x0000_9508,
        width: 2,
        operand_fields: &[],
    },
    operands: AVR_RET_OPERANDS,
    setup: setup_avr_ret_word::<0x9508>,
    execute: avr_execute_pointer,
    properties: AVR_RET_PROPERTIES,
};

// =============================== RETI ===============================
//
// Same as RET but additionally sets SREG.I = 1.

fn prop_reti_sreg(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if !post.cpu.flag(SREG_I) {
        return Err(PropFailure::new("RETI must set SREG.I = 1"));
    }
    // All non-I bits unchanged. SREG_I = 7 → mask = 0x7F.
    let mask_other = 0x7F;
    if (pre.cpu.sreg & mask_other) != (post.cpu.sreg & mask_other) {
        return Err(PropFailure::new_owned(format!(
            "RETI must not change non-I SREG bits: pre.SREG={:#04X}, post.SREG={:#04X}",
            pre.cpu.sreg, post.cpu.sreg
        )));
    }
    Ok(())
}

const AVR_RETI_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "PC ← (MEM[SP+2] << 8) | MEM[SP+1]",
        check: PropertyCheck::Custom(prop_ret_pc),
    },
    Property {
        name: "SP ← pre.SP + 2",
        check: PropertyCheck::Custom(prop_ret_sp),
    },
    Property {
        name: "all GPRs (r0..r31) unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_all_gprs_unchanged),
    },
    Property {
        name: "SREG.I ← 1; other SREG bits unchanged",
        check: PropertyCheck::Custom(prop_reti_sreg),
    },
    Property {
        name: "SRAM unchanged (RETI reads only)",
        check: PropertyCheck::Custom(prop_branch_sram_unchanged),
    },
];

pub const AVR_RETI: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR RETI",
    encoding: Encoding {
        base: 0x0000_9518,
        width: 2,
        operand_fields: &[],
    },
    operands: AVR_RET_OPERANDS,
    setup: setup_avr_ret_word::<0x9518>,
    execute: avr_execute_pointer,
    properties: AVR_RETI_PROPERTIES,
};

// =============================== IJMP ===============================
//
// PC ← Z (= R31:R30 little-endian pair). No flag, SP, GPR, or memory
// changes. (Z's underlying registers R30/R31 are read but not written,
// so "all GPRs unchanged" still holds.)

fn prop_ijmp_pc(pre: &AvrTestState, post: &AvrTestState, _ops: &[u64]) -> Result<(), PropFailure> {
    let expected = pre.cpu.z_reg() as u32;
    if post.cpu.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "IJMP PC mismatch: expected pre.Z = {:#06X}, got {:#010X}",
            expected, post.cpu.pc
        )))
    }
}

const AVR_IJMP_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "PC ← pre.Z",
        check: PropertyCheck::Custom(prop_ijmp_pc),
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
];

pub const AVR_IJMP: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR IJMP",
    encoding: Encoding {
        base: 0x0000_9409,
        width: 2,
        operand_fields: &[],
    },
    operands: AVR_IJMP_OPERANDS,
    setup: setup_avr_ijmp,
    execute: avr_execute_rd_rr,
    properties: AVR_IJMP_PROPERTIES,
};

// =============================== ICALL ===============================
//
// Push (pre.PC + 1) high-byte-first to stack; SP -= 2; PC ← pre.Z.

fn prop_icall_pc(pre: &AvrTestState, post: &AvrTestState, _ops: &[u64]) -> Result<(), PropFailure> {
    let expected = pre.cpu.z_reg() as u32;
    if post.cpu.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "ICALL PC mismatch: expected pre.Z = {:#06X}, got {:#010X}",
            expected, post.cpu.pc
        )))
    }
}

fn prop_icall_sp(pre: &AvrTestState, post: &AvrTestState, _ops: &[u64]) -> Result<(), PropFailure> {
    let expected = pre.cpu.sp.wrapping_sub(2);
    if post.cpu.sp == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "ICALL SP mismatch: expected pre.SP - 2 = {:#06X}, got {:#06X}",
            expected, post.cpu.sp
        )))
    }
}

/// Identical structure to RCALL's memory check: high@pre.SP,
/// low@pre.SP-1, all other window bytes unchanged.
fn prop_icall_memory(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let ret = pre.cpu.pc.wrapping_add(1) as u16;
    let high = (ret >> 8) as u8;
    let low = ret as u8;

    let pre_sp = pre.cpu.sp;
    let high_offset = pre_sp.wrapping_sub(pre.sram_window_base) as usize;
    let low_offset = high_offset.wrapping_sub(1);

    if post.sram_window[high_offset] != high {
        return Err(PropFailure::new_owned(format!(
            "ICALL high byte mismatch at MEM[pre.SP] ({:#06X}): expected {:#04X}, got {:#04X}",
            pre_sp, high, post.sram_window[high_offset]
        )));
    }
    if post.sram_window[low_offset] != low {
        return Err(PropFailure::new_owned(format!(
            "ICALL low byte mismatch at MEM[pre.SP - 1] ({:#06X}): expected {:#04X}, got {:#04X}",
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
                "ICALL collateral SRAM change at offset {}: pre={:#04X}, post={:#04X}",
                i, pre.sram_window[i], post.sram_window[i]
            )));
        }
    }
    Ok(())
}

const AVR_ICALL_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "PC ← pre.Z",
        check: PropertyCheck::Custom(prop_icall_pc),
    },
    Property {
        name: "SP ← pre.SP - 2",
        check: PropertyCheck::Custom(prop_icall_sp),
    },
    Property {
        name: "MEM[pre.SP] / [pre.SP - 1] = high/low(pre.PC + 1); other SRAM unchanged",
        check: PropertyCheck::Custom(prop_icall_memory),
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

pub const AVR_ICALL: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR ICALL",
    encoding: Encoding {
        base: 0x0000_9509,
        width: 2,
        operand_fields: &[],
    },
    operands: AVR_ICALL_OPERANDS,
    setup: setup_avr_icall,
    execute: avr_execute_pointer,
    properties: AVR_ICALL_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 42 — AVR CALL / JMP (22-bit absolute, 2-word)
// ---------------------------------------------------------------------------
//
// JMP k    (word1 = 0x940C, word2 = k[15:0])  PC ← k
// CALL k   (word1 = 0x940E, word2 = k[15:0])  push (PC + 2); SP -= 2; PC ← k
//
// Same 2-word `width: 4` form as LDS/STS. PC advance verified by the
// post-state PC equality (PcAdvanceBytes is not used — these instructions
// jump to an arbitrary target, not advance linearly).

// =============================== JMP ===============================

fn prop_jmp_pc(_pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let expected = ops[0] as u32 & 0x3F_FFFF;
    if post.cpu.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "JMP PC mismatch: expected k = {:#010X}, got {:#010X}",
            expected, post.cpu.pc
        )))
    }
}

const AVR_JMP_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "PC ← k",
        check: PropertyCheck::Custom(prop_jmp_pc),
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
];

pub const AVR_JMP: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR JMP k",
    encoding: Encoding {
        base: 0x0000_940C,
        width: 4,
        operand_fields: AVR_CALL_FIELDS,
    },
    operands: AVR_JMP_OPERANDS,
    setup: setup_avr_jmp,
    execute: avr_execute_rd_rr,
    properties: AVR_JMP_PROPERTIES,
};

// =============================== CALL ===============================

fn prop_call_pc(_pre: &AvrTestState, post: &AvrTestState, ops: &[u64]) -> Result<(), PropFailure> {
    let expected = ops[0] as u32 & 0x3F_FFFF;
    if post.cpu.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "CALL PC mismatch: expected k = {:#010X}, got {:#010X}",
            expected, post.cpu.pc
        )))
    }
}

fn prop_call_sp(pre: &AvrTestState, post: &AvrTestState, _ops: &[u64]) -> Result<(), PropFailure> {
    let expected = pre.cpu.sp.wrapping_sub(2);
    if post.cpu.sp == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "CALL SP mismatch: expected pre.SP - 2 = {:#06X}, got {:#06X}",
            expected, post.cpu.sp
        )))
    }
}

/// CALL pushes (pre.PC + 2) — note +2 not +1, since CALL is a 2-word
/// instruction and the executor pre-advances PC by `words = 2` before
/// the handler runs.
fn prop_call_memory(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let ret = pre.cpu.pc.wrapping_add(2) as u16;
    let high = (ret >> 8) as u8;
    let low = ret as u8;

    let pre_sp = pre.cpu.sp;
    let high_offset = pre_sp.wrapping_sub(pre.sram_window_base) as usize;
    let low_offset = high_offset.wrapping_sub(1);

    if post.sram_window[high_offset] != high {
        return Err(PropFailure::new_owned(format!(
            "CALL high byte mismatch at MEM[pre.SP] ({:#06X}): expected {:#04X}, got {:#04X}",
            pre_sp, high, post.sram_window[high_offset]
        )));
    }
    if post.sram_window[low_offset] != low {
        return Err(PropFailure::new_owned(format!(
            "CALL low byte mismatch at MEM[pre.SP - 1] ({:#06X}): expected {:#04X}, got {:#04X}",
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
                "CALL collateral SRAM change at offset {}: pre={:#04X}, post={:#04X}",
                i, pre.sram_window[i], post.sram_window[i]
            )));
        }
    }
    Ok(())
}

const AVR_CALL_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "PC ← k",
        check: PropertyCheck::Custom(prop_call_pc),
    },
    Property {
        name: "SP ← pre.SP - 2",
        check: PropertyCheck::Custom(prop_call_sp),
    },
    Property {
        name: "MEM[pre.SP] / [pre.SP - 1] = high/low(pre.PC + 2); other SRAM unchanged",
        check: PropertyCheck::Custom(prop_call_memory),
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

pub const AVR_CALL: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR CALL k",
    encoding: Encoding {
        base: 0x0000_940E,
        width: 4,
        operand_fields: AVR_CALL_FIELDS,
    },
    operands: AVR_CALL_OPERANDS,
    setup: setup_avr_call,
    execute: avr_execute_pointer,
    properties: AVR_CALL_PROPERTIES,
};
