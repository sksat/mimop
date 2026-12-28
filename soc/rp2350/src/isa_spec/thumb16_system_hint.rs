//! Thumb-16 system hint family specs.
//!
//! Phase S-2 Step 65: NOP / WFE / WFI / SEV / YIELD / CPSIE / CPSID and
//! the reserved-hint NOP catch-all. Shared helpers live in the parent
//! module (`use super::*`).

use super::*;

// ===========================================================================
// Phase S-2 Step 65 — RP2350 system hint family (6 specs)
// ===========================================================================
//
// No-operand 16-bit instructions; encoding is the entire word.
//
//   NOP    0xBF00   no-op
//   YIELD  0xBF10   yield hint (treated as NOP by current executor)
//   WFE    0xBF20   wait for event — sets state.wfe_requested
//   WFI    0xBF30   wait for interrupt — sets state.wfi_requested
//   SEV    0xBF40   send event       — sets state.sev_requested
//   CPSIE i  0xB662 enable interrupts (PRIMASK ← 0)
//   CPSID i  0xB672 disable interrupts (PRIMASK ← 1)
//
// All of them preserve r0..r12, sp_main, sp_process, and APSR. WFE/WFI/SEV
// only flip the `wfe_requested` / `wfi_requested` / `sev_requested` flags
// (sleep and wake are system-level); CPSIE/CPSID
// only flip PRIMASK. PC advances by 2.

const SYS_HINT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "init_apsr_n",
        kind: OperandKind::Flag,
    },
    OperandDef {
        name: "init_apsr_z",
        kind: OperandKind::Flag,
    },
    OperandDef {
        name: "init_apsr_c",
        kind: OperandKind::Flag,
    },
    OperandDef {
        name: "init_apsr_v",
        kind: OperandKind::Flag,
    },
];

fn setup_sys_hint(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.apsr.n = ops[0] != 0;
    state.reg.apsr.z = ops[1] != 0;
    state.reg.apsr.c = ops[2] != 0;
    state.reg.apsr.v = ops[3] != 0;
}

/// All 13 GPRs (R0..R12) unchanged. Used by every system-hint spec
/// since none of them touch the register file.
fn prop_sys_hint_all_gprs_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    for i in 0..13 {
        if pre.reg.r[i] != post.reg.r[i] {
            return Err(PropFailure::new(
                "system-hint instruction must not modify any GPR",
            ));
        }
    }
    Ok(())
}

fn prop_sys_hint_apsr_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.apsr == post.reg.apsr {
        Ok(())
    } else {
        Err(PropFailure::new(
            "system-hint instruction must not modify APSR",
        ))
    }
}

fn prop_sys_hint_sp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.sp_main() == post.reg.sp_main() && pre.reg.sp_process() == post.reg.sp_process() {
        Ok(())
    } else {
        Err(PropFailure::new(
            "system-hint instruction must not modify SP_main or SP_process",
        ))
    }
}

// =============================== NOP / YIELD ===============================
//
// Pure no-ops. Bless current behavior: every observable bit of state
// is unchanged except PC.

fn prop_nop_wfe_requested_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.wfe_requested == post.wfe_requested {
        Ok(())
    } else {
        Err(PropFailure::new("NOP/YIELD must not set wfe_requested"))
    }
}

fn prop_nop_wfi_requested_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.wfi_requested == post.wfi_requested {
        Ok(())
    } else {
        Err(PropFailure::new("instruction must not set wfi_requested"))
    }
}

fn prop_nop_sev_requested_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.sev_requested == post.sev_requested {
        Ok(())
    } else {
        Err(PropFailure::new("NOP/YIELD must not set sev_requested"))
    }
}

fn prop_primask_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.primask == post.primask {
        Ok(())
    } else {
        Err(PropFailure::new("instruction must not modify PRIMASK"))
    }
}

const NOP_LIKE_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_all_gprs_unchanged),
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_apsr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_sp_unchanged),
    },
    Property {
        name: "wfe_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_wfe_requested_unchanged),
    },
    Property {
        name: "wfi_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_wfi_requested_unchanged),
    },
    Property {
        name: "sev_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_sev_requested_unchanged),
    },
    Property {
        name: "PRIMASK unchanged",
        check: PropertyCheck::Custom(prop_primask_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const NOP: InstructionSpec<CpuState> = InstructionSpec {
    name: "NOP (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF00,
        width: 2,
        operand_fields: &[],
    },
    operands: SYS_HINT_OPERANDS,
    setup: setup_sys_hint,
    execute: execute_thumb16,
    properties: NOP_LIKE_PROPERTIES,
};

// NOP_RESERVED: catch-all spec for the 0xBF00..0xBFFF hint family.
// On M33 the IT block (0xBFXY where Y in 1..15) and the 5 named hints
// (NOP/YIELD/WFE/WFI/SEV at 0xBF00/10/30/40 — note SEV is 0x40 here,
// not 0x40 like rp2040) cover most of the range; what's left is 11
// reserved hint encodings (0xBF50/60/.../0xBFF0) that the decoder
// fires as `Nop`. The encoded `hint` operand is sidecar metadata —
// the matcher uses a `match_guard` (in `decoder_match_full.rs`) to
// limit this spec to those 11 encodings, mirroring rp2040's pattern.
const NOP_RESERVED_FIELDS: &[OperandField] = &[OperandField {
    name: "hint",
    bits: &[BitRange { lsb: 0, width: 8 }],
}];

pub const NOP_RESERVED_OP_HINT: usize = 0;

const NOP_RESERVED_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "hint",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_apsr_n",
        kind: OperandKind::Flag,
    },
    OperandDef {
        name: "init_apsr_z",
        kind: OperandKind::Flag,
    },
    OperandDef {
        name: "init_apsr_c",
        kind: OperandKind::Flag,
    },
    OperandDef {
        name: "init_apsr_v",
        kind: OperandKind::Flag,
    },
];

fn setup_nop_reserved(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.apsr.n = ops[1] != 0;
    state.reg.apsr.z = ops[2] != 0;
    state.reg.apsr.c = ops[3] != 0;
    state.reg.apsr.v = ops[4] != 0;
}

thumb16_spec!(
    NOP_RESERVED,
    "NOP-equivalent reserved hint (Thumb-16)",
    0x0000_BF00,
    NOP_RESERVED_FIELDS,
    NOP_RESERVED_OPERANDS,
    setup_nop_reserved,
    NOP_LIKE_PROPERTIES
);

pub const YIELD: InstructionSpec<CpuState> = InstructionSpec {
    name: "YIELD (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF10,
        width: 2,
        operand_fields: &[],
    },
    operands: SYS_HINT_OPERANDS,
    setup: setup_sys_hint,
    execute: execute_thumb16,
    properties: NOP_LIKE_PROPERTIES,
};

// =============================== WFI ===============================
//
// `wfi_requested ← true` (the system layer puts the core to sleep until a
// WFI wakeup event, ARMv8-M B2.1.2); every other observable state —
// including the WFE event flag — unchanged.

fn prop_wfi_requested_set(
    _pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.wfi_requested {
        Ok(())
    } else {
        Err(PropFailure::new("WFI must set wfi_requested = true"))
    }
}

const WFI_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_all_gprs_unchanged),
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_apsr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_sp_unchanged),
    },
    Property {
        name: "wfi_requested ← true",
        check: PropertyCheck::Custom(prop_wfi_requested_set),
    },
    Property {
        name: "wfe_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_wfe_requested_unchanged),
    },
    Property {
        name: "sev_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_sev_requested_unchanged),
    },
    Property {
        name: "PRIMASK unchanged",
        check: PropertyCheck::Custom(prop_primask_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

/// WFI (Wait For Interrupt) — Thumb-16 hint, 0xBF30. Requests WFI sleep
/// from the system layer (`wfi_requested`).
pub const WFI: InstructionSpec<CpuState> = InstructionSpec {
    name: "WFI (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF30,
        width: 2,
        operand_fields: &[],
    },
    operands: SYS_HINT_OPERANDS,
    setup: setup_sys_hint,
    execute: execute_thumb16,
    properties: WFI_PROPERTIES,
};

// =============================== WFE ===============================
//
// `wfe_requested ← true`; every other observable state unchanged.

fn prop_wfe_requested_set(
    _pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.wfe_requested {
        Ok(())
    } else {
        Err(PropFailure::new("WFE must set wfe_requested = true"))
    }
}

const WFE_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_all_gprs_unchanged),
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_apsr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_sp_unchanged),
    },
    Property {
        name: "wfe_requested ← true",
        check: PropertyCheck::Custom(prop_wfe_requested_set),
    },
    Property {
        name: "sev_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_sev_requested_unchanged),
    },
    Property {
        name: "PRIMASK unchanged",
        check: PropertyCheck::Custom(prop_primask_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const WFE: InstructionSpec<CpuState> = InstructionSpec {
    name: "WFE (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF20,
        width: 2,
        operand_fields: &[],
    },
    operands: SYS_HINT_OPERANDS,
    setup: setup_sys_hint,
    execute: execute_thumb16,
    properties: WFE_PROPERTIES,
};

// =============================== SEV ===============================

fn prop_sev_requested_set(
    _pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.sev_requested {
        Ok(())
    } else {
        Err(PropFailure::new("SEV must set sev_requested = true"))
    }
}

const SEV_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_all_gprs_unchanged),
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_apsr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_sp_unchanged),
    },
    Property {
        name: "wfe_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_wfe_requested_unchanged),
    },
    Property {
        name: "sev_requested ← true",
        check: PropertyCheck::Custom(prop_sev_requested_set),
    },
    Property {
        name: "PRIMASK unchanged",
        check: PropertyCheck::Custom(prop_primask_unchanged),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const SEV: InstructionSpec<CpuState> = InstructionSpec {
    name: "SEV (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF40,
        width: 2,
        operand_fields: &[],
    },
    operands: SYS_HINT_OPERANDS,
    setup: setup_sys_hint,
    execute: execute_thumb16,
    properties: SEV_PROPERTIES,
};

// =============================== CPSIE i / CPSID i ===============================

fn prop_cpsie_primask_clear(
    _pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if !post.primask {
        Ok(())
    } else {
        Err(PropFailure::new(
            "CPSIE i must clear PRIMASK (interrupts enabled)",
        ))
    }
}

fn prop_cpsid_primask_set(
    _pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.primask {
        Ok(())
    } else {
        Err(PropFailure::new(
            "CPSID i must set PRIMASK (interrupts disabled)",
        ))
    }
}

const CPSIE_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_all_gprs_unchanged),
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_apsr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_sp_unchanged),
    },
    Property {
        name: "wfe_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_wfe_requested_unchanged),
    },
    Property {
        name: "sev_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_sev_requested_unchanged),
    },
    Property {
        name: "PRIMASK ← 0",
        check: PropertyCheck::Custom(prop_cpsie_primask_clear),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const CPSIE: InstructionSpec<CpuState> = InstructionSpec {
    name: "CPSIE i (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_B662,
        width: 2,
        operand_fields: &[],
    },
    operands: SYS_HINT_OPERANDS,
    setup: setup_sys_hint,
    execute: execute_thumb16,
    properties: CPSIE_PROPERTIES,
};

const CPSID_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_all_gprs_unchanged),
    },
    Property {
        name: "APSR unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_apsr_unchanged),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sys_hint_sp_unchanged),
    },
    Property {
        name: "wfe_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_wfe_requested_unchanged),
    },
    Property {
        name: "sev_requested unchanged",
        check: PropertyCheck::Custom(prop_nop_sev_requested_unchanged),
    },
    Property {
        name: "PRIMASK ← 1",
        check: PropertyCheck::Custom(prop_cpsid_primask_set),
    },
    Property {
        name: "PC advances by 2",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

pub const CPSID: InstructionSpec<CpuState> = InstructionSpec {
    name: "CPSID i (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_B672,
        width: 2,
        operand_fields: &[],
    },
    operands: SYS_HINT_OPERANDS,
    setup: setup_sys_hint,
    execute: execute_thumb16,
    properties: CPSID_PROPERTIES,
};

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB16_SYSTEM_HINT_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    // NOP_RESERVED claims 0xBF50/60/.../0xBFF0 (11 reserved hint
    // encodings the decoder fires as Nop). Guard restricts to
    // `(hint & 0xF) == 0 && hint >= 0x50` so it doesn't claim NOP /
    // YIELD / WFE / WFI / SEV (lower-nibble 0, hint < 0x50) or the
    // IT block (lower-nibble != 0, 240 encodings).
    match_entry_with_guard(&NOP_RESERVED, |ops: &[u64]| {
        let hint = ops[NOP_RESERVED_OP_HINT];
        (hint & 0xF) == 0 && hint >= 0x50
    }),
    match_entry(&NOP),
    match_entry(&YIELD),
    match_entry(&WFI),
    match_entry(&WFE),
    match_entry(&SEV),
    match_entry(&CPSIE),
    match_entry(&CPSID),
];
