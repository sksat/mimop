//! Thumb-2 (32-bit) barrier specs.
//!
//! Phase S-2 Step 69: DSB/DMB/ISB memory and instruction barriers.
//! Shared helpers live in the parent module (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 69 — Thumb-2 (32-bit) memory / instruction barriers
// ---------------------------------------------------------------------------
//
// DSB / DMB / ISB share the encoding
// `1111 0011 1011 1111 1000 1111 op[3:0] option[3:0]`. ARMv8-M only
// defines option = 0xF (SY), so the option field is baked into the
// base instead of randomized — generating reserved values would teach
// the conformance suite that they are valid NOPs, which they are not.
//
// All three are NOPs in single-core RP2350 execution: every register,
// flag, and system field unchanged; PC advances by 4.

const BARRIER_FIELDS: &[OperandField] = &[];

const BARRIER_OPERANDS: &[OperandDef] = &[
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

const BARRIER_OP_INIT_WFE: usize = 0;
const BARRIER_OP_INIT_SEV: usize = 1;
const BARRIER_OP_INIT_PRIMASK: usize = 2;

fn setup_barrier(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.wfe_requested = ops[BARRIER_OP_INIT_WFE] != 0;
    state.sev_requested = ops[BARRIER_OP_INIT_SEV] != 0;
    state.reg.primask = ops[BARRIER_OP_INIT_PRIMASK] != 0;
}

fn prop_barrier_no_state_change(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.r != post.reg.r {
        return Err(PropFailure::new("barrier must not modify any GPR"));
    }
    if pre.reg.sp_main != post.reg.sp_main || pre.reg.sp_process != post.reg.sp_process {
        return Err(PropFailure::new("barrier must not modify SP"));
    }
    if pre.reg.lr != post.reg.lr {
        return Err(PropFailure::new("barrier must not modify LR"));
    }
    if pre.wfe_requested != post.wfe_requested {
        return Err(PropFailure::new("barrier must not modify wfe_requested"));
    }
    if pre.sev_requested != post.sev_requested {
        return Err(PropFailure::new("barrier must not modify sev_requested"));
    }
    if pre.reg.primask != post.reg.primask {
        return Err(PropFailure::new("barrier must not modify PRIMASK"));
    }
    Ok(())
}

const BARRIER_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "all GPRs/SP/LR/system state unchanged",
        check: PropertyCheck::Custom(prop_barrier_no_state_change),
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
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const DSB: InstructionSpec<CpuState> = InstructionSpec {
    name: "DSB (Thumb-2)",
    encoding: Encoding {
        base: 0x8F4F_F3BF,
        width: 4,
        operand_fields: BARRIER_FIELDS,
    },
    operands: BARRIER_OPERANDS,
    setup: setup_barrier,
    execute: execute_thumb16,
    properties: BARRIER_PROPERTIES,
};

pub const DMB: InstructionSpec<CpuState> = InstructionSpec {
    name: "DMB (Thumb-2)",
    encoding: Encoding {
        base: 0x8F5F_F3BF,
        width: 4,
        operand_fields: BARRIER_FIELDS,
    },
    operands: BARRIER_OPERANDS,
    setup: setup_barrier,
    execute: execute_thumb16,
    properties: BARRIER_PROPERTIES,
};

pub const ISB: InstructionSpec<CpuState> = InstructionSpec {
    name: "ISB (Thumb-2)",
    encoding: Encoding {
        base: 0x8F6F_F3BF,
        width: 4,
        operand_fields: BARRIER_FIELDS,
    },
    operands: BARRIER_OPERANDS,
    setup: setup_barrier,
    execute: execute_thumb16,
    properties: BARRIER_PROPERTIES,
};

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB32_BARRIERS_MATCH_ENTRIES: &[MatchEntry<CpuState>] =
    &[match_entry(&DSB), match_entry(&DMB), match_entry(&ISB)];
