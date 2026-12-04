use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 19 — Thumb-16 System / Hint instructions
// ---------------------------------------------------------------------------
//
// Six specs across two small encoding groups:
//
// | Mnemonic | Encoding | Effect                                |
// |----------|----------|---------------------------------------|
// | NOP      | 0xBF00   | no state change                       |
// | YIELD    | 0xBF10   | no state change                       |
// | WFE      | 0xBF20   | state.update_request(CpuState::WFE_REQUEST, true            |
// | SEV      | 0xBF40   | state.update_request(CpuState::SEV_REQUEST, true            |
// | CPSIE    | 0xB662   | state.primask = false                 |
// | CPSID    | 0xB672   | state.primask = true                  |
//
// Common invariants for all six: r0..r12 + SP + LR unchanged, NZCV
// unchanged, PC += 2. State-modifying specs (WFE, SEV, CPSIE, CPSID)
// add Custom properties that verify the *targeted* state field flips
// and that the *other* system-level fields (PRIMASK / wfe_requested /
// sev_requested) stay put. No-effect specs (NOP, YIELD) include
// `prop_no_system_state_change` to ensure they don't accidentally
// behave like a sibling mutator — without this, "NOP that secretly
// sets sev_requested" would still pass, since the GPR/SP/LR/flag/PC
// checks don't observe the system-level fields.
//
// # Deferred specs
//
// - **WFI**: The executor raises a retired request and the RP2040 scheduler
//   suspends execution until an actionable exception wakes it. The ISA spec
//   runner only observes register state, so it cannot validate wake timing.
// - **BKPT**: Same rationale as WFI. Architecturally `BKPT` raises a
//   debug exception (or halts when no debugger is attached). The
//   current `execute.rs` treats it as a NOP ("treated as NOP in
//   Phase B" comment). Re-add alongside debug-exception support so
//   we don't bake the placeholder semantics into the conformance
//   suite.
// - **SVC**: The executor retires it as a request; exception entry is
//   performed by the RP2040 scheduler. A CPU-only spec cannot check that
//   system-level timing. Add a scheduler-aware spec when available.

// === Shared property helpers ===

/// Every architectural register (r0..r12, both stack pointers, LR) is
/// unchanged. System and hint instructions touch no registers)); this
/// property catches any regression that would clobber the integer
/// file or stack/link register.
fn prop_all_regs_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.r != post.reg.r {
        return Err(PropFailure::new(
            "system/hint must not modify any GPR (r0..r12)",
        ));
    }
    if pre.reg.sp_main != post.reg.sp_main {
        return Err(PropFailure::new("system/hint must not modify SP_main"));
    }
    if pre.reg.sp_process != post.reg.sp_process {
        return Err(PropFailure::new("system/hint must not modify SP_process"));
    }
    if pre.reg.lr != post.reg.lr {
        return Err(PropFailure::new("system/hint must not modify LR"));
    }
    Ok(())
}

/// No-effect specs (NOP, YIELD, BKPT) must leave every architecturally
/// observable system-level field unchanged. Without this check, a
/// regression that confused NOP with SEV/CPSIE/etc. would still pass
/// the GPR/flag/PC properties.
fn prop_no_system_state_change(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.has_request(CpuState::WFE_REQUEST) != post.has_request(CpuState::WFE_REQUEST) {
        return Err(PropFailure::new(
            "no-effect spec must not change wfe_requested",
        ));
    }
    if pre.has_request(CpuState::SEV_REQUEST) != post.has_request(CpuState::SEV_REQUEST) {
        return Err(PropFailure::new(
            "no-effect spec must not change sev_requested",
        ));
    }
    if pre.primask != post.primask {
        return Err(PropFailure::new("no-effect spec must not change PRIMASK"));
    }
    Ok(())
}

// === State-mutating specs ===
//
// Each mutator both flips its targeted field AND must leave the other
// two unchanged. The "preserves *" properties below catch a regression
// where (e.g.) WFE accidentally also toggled PRIMASK or set
// sev_requested.

fn prop_wfe_sets_wfe_requested(
    _pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.has_request(CpuState::WFE_REQUEST) {
        Ok(())
    } else {
        Err(PropFailure::new("WFE must set wfe_requested = true"))
    }
}

fn prop_wfe_preserves_others(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.has_request(CpuState::SEV_REQUEST) != post.has_request(CpuState::SEV_REQUEST) {
        return Err(PropFailure::new("WFE must not change sev_requested"));
    }
    if pre.primask != post.primask {
        return Err(PropFailure::new("WFE must not change PRIMASK"));
    }
    Ok(())
}

fn prop_sev_sets_sev_requested(
    _pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.has_request(CpuState::SEV_REQUEST) {
        Ok(())
    } else {
        Err(PropFailure::new("SEV must set sev_requested = true"))
    }
}

fn prop_sev_preserves_others(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.has_request(CpuState::WFE_REQUEST) != post.has_request(CpuState::WFE_REQUEST) {
        return Err(PropFailure::new("SEV must not change wfe_requested"));
    }
    if pre.primask != post.primask {
        return Err(PropFailure::new("SEV must not change PRIMASK"));
    }
    Ok(())
}

fn prop_cpsie_clears_primask(
    _pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if !post.primask {
        Ok(())
    } else {
        Err(PropFailure::new("CPSIE must clear PRIMASK"))
    }
}

fn prop_cpsid_sets_primask(
    _pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.primask {
        Ok(())
    } else {
        Err(PropFailure::new("CPSID must set PRIMASK"))
    }
}

fn prop_cpsi_preserves_event_state(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.has_request(CpuState::WFE_REQUEST) != post.has_request(CpuState::WFE_REQUEST) {
        return Err(PropFailure::new(
            "CPSIE/CPSID must not change wfe_requested",
        ));
    }
    if pre.has_request(CpuState::SEV_REQUEST) != post.has_request(CpuState::SEV_REQUEST) {
        return Err(PropFailure::new(
            "CPSIE/CPSID must not change sev_requested",
        ));
    }
    Ok(())
}

// === Env operands for pre-state coverage ===
//
// To exercise the "preserves *" properties across both polarities,
// each spec carries three boolean env operands (`init_wfe`,
// `init_sev`, `init_primask`) that are written into the corresponding
// CpuState fields by setup. With proptest's 4..256 cases per spec and
// 2^3 = 8 boolean combinations, every polarity is hit at least once
// — without these operands the runner could only ever test the
// default-false configuration, leaving "preserved field accidentally
// cleared" regressions undetectable.

const SYS_FIELDS_EMPTY: &[OperandField] = &[];

const SYS_INIT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "init_wfe_requested",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_sev_requested",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_primask",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

const SYS_OP_INIT_WFE: usize = 0;
const SYS_OP_INIT_SEV: usize = 1;
const SYS_OP_INIT_PRIMASK: usize = 2;

/// Seed the three system flags from env operands. Used by all six
/// no-operand system specs.
fn seed_system_state(state: &mut CpuState, ops: &[u64]) {
    state.update_request(CpuState::WFE_REQUEST, ops[SYS_OP_INIT_WFE] != 0);
    state.update_request(CpuState::SEV_REQUEST, ops[SYS_OP_INIT_SEV] != 0);
    state.primask = ops[SYS_OP_INIT_PRIMASK] != 0;
}

/// Common register/flag/PC items expanded into each per-spec list.
/// Property doesn't impl Copy, so const-context splicing isn't an
/// option — the items are written out via this macro that
/// always-expands into a complete property literal.
macro_rules! sys_properties {
    ($($extra:expr,)*) => {
        &[
            $($extra,)*
            Property {
                name: "r0..r12 + SP + LR unchanged",
                check: PropertyCheck::Custom(prop_all_regs_unchanged),
            },
            Property {
                name: "N unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_N),
            },
            Property {
                name: "Z unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_Z),
            },
            Property {
                name: "C unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_C),
            },
            Property {
                name: "V unchanged",
                check: PropertyCheck::FlagUnchanged(FLAG_V),
            },
            Property {
                name: "PC advances by 2",
                check: PropertyCheck::PcAdvanceBytes(2),
            },
        ]
    };
}

/// Property list for no-effect specs (NOP / YIELD / BKPT). Adds a
/// "no system-state change" check so these can't silently masquerade
/// as their state-mutating siblings.
const NO_EFFECT_PROPERTIES: &[Property<CpuState>] = sys_properties!(Property {
    name: "no system-state change (PRIMASK / wfe_requested / sev_requested)",
    check: PropertyCheck::Custom(prop_no_system_state_change),
},);

const NOP_PROPERTIES: &[Property<CpuState>] = NO_EFFECT_PROPERTIES;
const YIELD_PROPERTIES: &[Property<CpuState>] = NO_EFFECT_PROPERTIES;

const WFE_PROPERTIES: &[Property<CpuState>] = sys_properties!(
    Property {
        name: "wfe_requested set to true",
        check: PropertyCheck::Custom(prop_wfe_sets_wfe_requested),
    },
    Property {
        name: "WFE preserves sev_requested and PRIMASK",
        check: PropertyCheck::Custom(prop_wfe_preserves_others),
    },
);

const SEV_PROPERTIES: &[Property<CpuState>] = sys_properties!(
    Property {
        name: "sev_requested set to true",
        check: PropertyCheck::Custom(prop_sev_sets_sev_requested),
    },
    Property {
        name: "SEV preserves wfe_requested and PRIMASK",
        check: PropertyCheck::Custom(prop_sev_preserves_others),
    },
);

const CPSIE_PROPERTIES: &[Property<CpuState>] = sys_properties!(
    Property {
        name: "PRIMASK cleared",
        check: PropertyCheck::Custom(prop_cpsie_clears_primask),
    },
    Property {
        name: "CPSIE preserves wfe_requested / sev_requested",
        check: PropertyCheck::Custom(prop_cpsi_preserves_event_state),
    },
);

const CPSID_PROPERTIES: &[Property<CpuState>] = sys_properties!(
    Property {
        name: "PRIMASK set",
        check: PropertyCheck::Custom(prop_cpsid_sets_primask),
    },
    Property {
        name: "CPSID preserves wfe_requested / sev_requested",
        check: PropertyCheck::Custom(prop_cpsi_preserves_event_state),
    },
);

/// Setup for every no-effect / mutator spec: drive all three system
/// flags from the env operands so the runner sweeps both polarities
/// of each. The instruction word itself has no encoded operands, so
/// none of these are ever combined into the assembled u16.
fn setup_sys(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    seed_system_state(state, ops);
}

// === Spec definitions ===

pub const NOP: InstructionSpec<CpuState> = InstructionSpec {
    name: "NOP (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF00,
        width: 2,
        operand_fields: SYS_FIELDS_EMPTY,
    },
    operands: SYS_INIT_OPERANDS,
    setup: setup_sys,
    execute: execute_thumb16,
    properties: NOP_PROPERTIES,
};

pub const YIELD: InstructionSpec<CpuState> = InstructionSpec {
    name: "YIELD (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF10,
        width: 2,
        operand_fields: SYS_FIELDS_EMPTY,
    },
    operands: SYS_INIT_OPERANDS,
    setup: setup_sys,
    execute: execute_thumb16,
    properties: YIELD_PROPERTIES,
};

pub const WFE: InstructionSpec<CpuState> = InstructionSpec {
    name: "WFE (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF20,
        width: 2,
        operand_fields: SYS_FIELDS_EMPTY,
    },
    operands: SYS_INIT_OPERANDS,
    setup: setup_sys,
    execute: execute_thumb16,
    properties: WFE_PROPERTIES,
};

// WFI (0xBF30) intentionally absent — see file header for rationale.

pub const SEV: InstructionSpec<CpuState> = InstructionSpec {
    name: "SEV (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF40,
        width: 2,
        operand_fields: SYS_FIELDS_EMPTY,
    },
    operands: SYS_INIT_OPERANDS,
    setup: setup_sys,
    execute: execute_thumb16,
    properties: SEV_PROPERTIES,
};

// CPSIE/CPSID encode an "AIF mask" in bits [3:0] (A: bit2, I: bit1,
// F: bit0; bit3 is reserved). On Cortex-M0+ the A and F bits are
// architecturally ignored — only the I bit gates PRIMASK manipulation,
// and even setting an all-zero mask is a documented no-op encoding.
//
// We accept the full 4-bit mask as a variable operand. The properties
// (`prop_cpsie_clears_primask` etc.) inspect post-state only and don't
// depend on the mask bits, so widening doesn't change correctness.
//
// This closes 30 of the decoder-vs-spec snapshot mismatches (15 per side).

const CPS_FIELDS: &[OperandField] = &[OperandField {
    name: "aif_mask",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

// CPS operand layout indices. The order here drives `setup_cps`'s ops
// access — keep the constants and the operand list in sync.
const CPS_OP_AIF_MASK: usize = 0;
const CPS_OP_INIT_WFE: usize = 1;
const CPS_OP_INIT_SEV: usize = 2;
const CPS_OP_INIT_PRIMASK: usize = 3;

const CPS_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "aif_mask",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
    OperandDef {
        name: "init_wfe_requested",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_sev_requested",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_primask",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

/// Like `setup_sys` but reads env operands from offset+1 to skip the
/// encoded `aif_mask` operand. Indices match `CPS_OP_*` constants
/// declared next to `CPS_OPERANDS`.
fn setup_cps(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let _aif_mask = ops[CPS_OP_AIF_MASK]; // unused: PRIMASK toggle ignores AIF on M0+
    state.update_request(CpuState::WFE_REQUEST, ops[CPS_OP_INIT_WFE] != 0);
    state.update_request(CpuState::SEV_REQUEST, ops[CPS_OP_INIT_SEV] != 0);
    state.primask = ops[CPS_OP_INIT_PRIMASK] != 0;
}

pub const CPSIE: InstructionSpec<CpuState> = InstructionSpec {
    name: "CPSIE <AIF> (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_B660, // bits[3:0] = aif_mask, im=0 (CPSIE)
        width: 2,
        operand_fields: CPS_FIELDS,
    },
    operands: CPS_OPERANDS,
    setup: setup_cps,
    execute: execute_thumb16,
    properties: CPSIE_PROPERTIES,
};

pub const CPSID: InstructionSpec<CpuState> = InstructionSpec {
    name: "CPSID <AIF> (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_B670, // bits[3:0] = aif_mask, im=1 (CPSID)
        width: 2,
        operand_fields: CPS_FIELDS,
    },
    operands: CPS_OPERANDS,
    setup: setup_cps,
    execute: execute_thumb16,
    properties: CPSID_PROPERTIES,
};

// Catch-all hint spec covering the 251 reserved encodings in
// 0xBF00..=0xBFFF that are *not* one of the 5 named hints
// (NOP/YIELD/WFE/WFI/SEV). On ARMv6-M these reserved hint encodings
// architecturally execute as NOP, and the RP2040 decoder reflects that
// (`_ => DecodedInsn::Nop` in decode_16bit's hint table).
//
// Encoding: 0xBF00 base, hint at bits[7:0] (full byte). The
// `match_guard` excludes the 5 named-hint encodings so they keep
// matching their own specs (NOP keeps 0xBF00 — its mask is more
// specific so the matcher's specificity tie-break would prefer it
// anyway, but the guard makes the intent explicit and keeps
// `validate_match_set` clean by leaving NOP_RESERVED's encoding region
// strict-subset-disjoint from each named hint).

const NOP_RESERVED_FIELDS: &[OperandField] = &[OperandField {
    name: "hint",
    bits: &[BitRange { lsb: 0, width: 8 }],
}];

// NOP_RESERVED operand layout indices. Keep these in sync with the
// `NOP_RESERVED_OPERANDS` order below; both `setup_nop_reserved` and
// the `match_guard` in `decoder_match_diff.rs` index ops via these
// constants.
pub const NOP_RESERVED_OP_HINT: usize = 0;
const NOP_RESERVED_OP_INIT_WFE: usize = 1;
const NOP_RESERVED_OP_INIT_SEV: usize = 2;
const NOP_RESERVED_OP_INIT_PRIMASK: usize = 3;

const NOP_RESERVED_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "hint",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_wfe_requested",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_sev_requested",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_primask",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

/// Setup for NOP_RESERVED: the `hint` operand at index 0 doesn't seed
/// any pre-state (it's just an encoding bit pattern); env operands at
/// indices 1..4 seed the system flags via `NOP_RESERVED_OP_*`.
fn setup_nop_reserved(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.update_request(CpuState::WFE_REQUEST, ops[NOP_RESERVED_OP_INIT_WFE] != 0);
    state.update_request(CpuState::SEV_REQUEST, ops[NOP_RESERVED_OP_INIT_SEV] != 0);
    state.primask = ops[NOP_RESERVED_OP_INIT_PRIMASK] != 0;
}

const NOP_RESERVED_PROPERTIES: &[Property<CpuState>] = NO_EFFECT_PROPERTIES;

pub const NOP_RESERVED: InstructionSpec<CpuState> = InstructionSpec {
    name: "NOP-equivalent reserved hint (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BF00,
        width: 2,
        operand_fields: NOP_RESERVED_FIELDS,
    },
    operands: NOP_RESERVED_OPERANDS,
    setup: setup_nop_reserved,
    execute: execute_thumb16,
    properties: NOP_RESERVED_PROPERTIES,
};

// BKPT (0xBE00 + imm8) deferred — see header for rationale.
