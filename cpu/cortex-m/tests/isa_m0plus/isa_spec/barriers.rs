use super::*;

// ---------------------------------------------------------------------------
// — Thumb-2 (32-bit) memory / instruction barriers
// ---------------------------------------------------------------------------
//
// Three Thumb-2 instructions sharing the encoding
// `1111 0011 1011 1111 1000 1111 op[3:0] option[3:0]`:
//
// | Mnemonic | hw2 op | Effect (RP2040)            |
// |----------|--------|----------------------------|
// | DSB      | 0x4    | NOP on single core         |
// | DMB      | 0x5    | NOP on single core         |
// | ISB      | 0x6    | NOP on single core         |
//
// In a u32 LE word with `(hw2 << 16) | hw1`:
// - hw1 = 0xF3BF
// - hw2 = 0x8F4F / 0x8F5F / 0x8F6F  (option fixed at 0xF = SY)
// - bases = 0x8F4F_F3BF / 0x8F5F_F3BF / 0x8F6F_F3BF
//
// # Option field
//
// ARMv6-M only defines the **SY** (Full system, `option = 0xF`)
// encoding for these barriers; values 0x0..=0xE are reserved.
// We bake `option = 0xF` into the encoding base instead of exposing
// it as a runner-driven operand — generating reserved values would
// teach the conformance suite that they are valid NOPs, which they
// are not.
//
// All three are NOPs in single-core execution: every
// architectural register, flag, and system field must be unchanged,
// and PC advances by 4 (32-bit instruction).

/// No encoded operands — `option = 0xF` is baked into the base.
const BARRIER_FIELDS: &[OperandField] = &[];

/// Three boolean env operands sweep system-state polarity, mirroring
/// the system_hint specs. Without these, regressions that flipped any
/// of `wfe_requested` / `sev_requested` / `primask` could only be
/// detected starting from the default-false configuration.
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
    state.update_request(crate::CoreState::WFE_REQUEST, ops[BARRIER_OP_INIT_WFE] != 0);
    state.update_request(crate::CoreState::SEV_REQUEST, ops[BARRIER_OP_INIT_SEV] != 0);
    state.primask = ops[BARRIER_OP_INIT_PRIMASK] != 0;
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
    if pre.has_request(crate::CoreState::WFE_REQUEST)
        != post.has_request(crate::CoreState::WFE_REQUEST)
    {
        return Err(PropFailure::new("barrier must not modify wfe_requested"));
    }
    if pre.has_request(crate::CoreState::SEV_REQUEST)
        != post.has_request(crate::CoreState::SEV_REQUEST)
    {
        return Err(PropFailure::new("barrier must not modify sev_requested"));
    }
    if pre.primask != post.primask {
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

/// DSB: Data Synchronization Barrier. NOP on single-core RP2040.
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

/// DMB: Data Memory Barrier. NOP on single-core RP2040.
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

/// ISB: Instruction Synchronization Barrier. NOP on single-core RP2040.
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
