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
