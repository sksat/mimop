use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 44 — AVR LPM (Load Program Memory) family (3 specs)
// ---------------------------------------------------------------------------
//
// Three forms reading from the Harvard program-memory side
// (`state.flash`):
//
//   LPM           (0x95C8)        R0 ← flash[Z]
//   LPM Rd, Z     (0x9004 | d<<4) Rd ← flash[Z]
//   LPM Rd, Z+    (0x9005 | d<<4) Rd ← flash[Z]; Z ← Z + 1
//
// The executor uses `flash.get(Z).copied().unwrap_or(0)`, so reads
// past the end of `state.flash` (16 bytes) deliver 0. Our setup pins
// `init_z ∈ 0..=15`, keeping every read in-bounds and verifying byte
// accuracy across the whole flash buffer.

// =============================== LPM (no-arg) ===============================

fn prop_lpm_noarg_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let z = pre.cpu.z_reg() as usize;
    let expected = pre.flash.get(z).copied().unwrap_or(0);
    if post.cpu.r[0] == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "LPM: post.R0 expected flash[Z={}] = {:#04X}, got {:#04X}",
            z, expected, post.cpu.r[0]
        )))
    }
}

fn prop_lpm_noarg_other_regs_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    for i in 1..32 {
        if pre.cpu.r[i] != post.cpu.r[i] {
            return Err(PropFailure::new_owned(format!(
                "LPM (no-arg) must not modify r{} (only R0)",
                i
            )));
        }
    }
    Ok(())
}

const AVR_LPM_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "R0 ← flash[pre.Z]",
        check: PropertyCheck::Custom(prop_lpm_noarg_result),
    },
    Property {
        name: "all GPRs except R0 unchanged",
        check: PropertyCheck::Custom(prop_lpm_noarg_other_regs_unchanged),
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

pub const AVR_LPM: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR LPM",
    encoding: Encoding {
        base: 0x0000_95C8,
        width: 2,
        operand_fields: &[],
    },
    operands: AVR_LPM_NOARG_OPERANDS,
    setup: setup_avr_lpm_noarg,
    execute: avr_execute_rd_rr,
    properties: AVR_LPM_PROPERTIES,
};

// =============================== LPM Rd, Z ===============================

fn prop_lpmz_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let z = pre.cpu.z_reg() as usize;
    let expected = pre.flash.get(z).copied().unwrap_or(0);
    if post.cpu.r[d] == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "LPM Rd, Z: post.r[{}] expected flash[Z={}] = {:#04X}, got {:#04X}",
            d, z, expected, post.cpu.r[d]
        )))
    }
}

const AVR_LPMZ_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "Rd ← flash[pre.Z]",
        check: PropertyCheck::Custom(prop_lpmz_result),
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
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_avr_skip_sp_unchanged),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const AVR_LPMZ: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR LPM Rd, Z",
    encoding: Encoding {
        base: 0x0000_9004,
        width: 2,
        operand_fields: AVR_LPM_REG_FIELDS,
    },
    operands: AVR_LPM_REG_OPERANDS,
    setup: setup_avr_lpm_reg::<0x9004>,
    execute: avr_execute_rd_rr,
    properties: AVR_LPMZ_PROPERTIES,
};

// =============================== LPM Rd, Z+ ===============================

fn prop_lpmzinc_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    let z = pre.cpu.z_reg() as usize;
    let expected = pre.flash.get(z).copied().unwrap_or(0);
    if post.cpu.r[d] == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "LPM Rd, Z+: post.r[{}] expected flash[Z={}] = {:#04X}, got {:#04X}",
            d, z, expected, post.cpu.r[d]
        )))
    }
}

fn prop_lpmzinc_z_post(
    pre: &AvrTestState,
    post: &AvrTestState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let expected = pre.cpu.z_reg().wrapping_add(1);
    if post.cpu.z_reg() == expected {
        Ok(())
    } else {
        Err(PropFailure::new_owned(format!(
            "LPM Rd, Z+: post.Z={:#06X}, expected pre.Z + 1 = {:#06X}",
            post.cpu.z_reg(),
            expected
        )))
    }
}

/// Like [`prop_avr_all_gprs_unchanged_except_op0`] but additionally
/// excludes R30 and R31 (= Z's underlying registers, which the
/// LpmZInc executor overwrites via `set_z_reg`).
fn prop_lpmzinc_other_regs_unchanged(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = ops[0] as usize;
    for i in 0..32 {
        if i == d || i == 30 || i == 31 {
            continue;
        }
        if pre.cpu.r[i] != post.cpu.r[i] {
            return Err(PropFailure::new_owned(format!(
                "LPM Rd, Z+ must not modify r{} (only Rd, R30, R31)",
                i
            )));
        }
    }
    Ok(())
}

const AVR_LPMZINC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "Rd ← flash[pre.Z]",
        check: PropertyCheck::Custom(prop_lpmzinc_result),
    },
    Property {
        name: "Z ← pre.Z + 1",
        check: PropertyCheck::Custom(prop_lpmzinc_z_post),
    },
    Property {
        name: "all GPRs except Rd, R30, R31 unchanged",
        check: PropertyCheck::Custom(prop_lpmzinc_other_regs_unchanged),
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

pub const AVR_LPMZINC: InstructionSpec<AvrTestState> = InstructionSpec {
    name: "AVR LPM Rd, Z+",
    encoding: Encoding {
        base: 0x0000_9005,
        width: 2,
        operand_fields: AVR_LPM_REG_FIELDS,
    },
    operands: AVR_LPM_REG_OPERANDS,
    setup: setup_avr_lpm_reg::<0x9005>,
    execute: avr_execute_rd_rr,
    properties: AVR_LPMZINC_PROPERTIES,
};
