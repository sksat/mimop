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
// `1111 0011 1011 1111 1000 1111 op[3:0] option[3:0]`, where `op` is
// 4 for DSB, 5 for DMB, 6 for ISB. The decoder discriminates the
// barrier kind on hw2[15:4] alone (`hw2 & 0xFFF0`) and accepts **any**
// option[3:0] value 0..15 for every barrier. ARMv8-M defines a subset
// of options as named (DMB/DSB: SY=0xF, ST=0xE, ISH=0xB, ISHST=0xA,
// NSH=0x7, NSHST=0x6, OSH=0x3, OSHST=0x2; ISB: SY=0xF) and labels the
// remainder RESERVED / CONSTRAINED UNPREDICTABLE.
//
// Coverage choice (THUMB32_COVERAGE.md Follow-up ③): widen the option
// field to the full 4-bit immediate domain (0..15). Rationale:
//   * The decoder already accepts all 16 values; baking option=SY in
//     the spec base leaves 15 words per barrier (45 total) in the
//     [2b] structural gap. Modelling the field as an immediate domain
//     closes the gap and surfaces the executor's NOP semantics on the
//     full encoding space the decoder admits.
//   * The executor treats DMB/DSB/ISB identically (NOP, PC += 4)
//     regardless of `option`, so widening preserves semantic
//     correctness on the single-core machine model.
//   * Reserved encodings are CONSTRAINED UNPREDICTABLE on real
//     silicon — modelling them as NOPs matches our decoder and is the
//     conservative "act as named-equivalent" allowed treatment until
//     Pico 2 HIL evidence forces a narrower fidelity decision.
//
// All three remain NOPs in single-core RP2350 execution: every
// register, flag, and system field unchanged; PC advances by 4.

const BARRIER_FIELDS: &[OperandField] = &[OperandField {
    name: "option",
    // hw2[3:0] occupies bits [19:16] of the assembled `u32` word
    // (hw1 in [15:0], hw2 in [31:16]).
    bits: &[BitRange { lsb: 16, width: 4 }],
}];

const BARRIER_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "option",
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

const BARRIER_OP_INIT_WFE: usize = 1;
const BARRIER_OP_INIT_SEV: usize = 2;
const BARRIER_OP_INIT_PRIMASK: usize = 3;

fn setup_barrier(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    // `option` (ops[0]) is encoded into the instruction word by the
    // runner via the operand_field; the executor ignores it (NOP), so
    // no setup-time state derives from it.
    state.wfe_requested = ops[BARRIER_OP_INIT_WFE] != 0;
    state.sev_requested = ops[BARRIER_OP_INIT_SEV] != 0;
    state.reg.primask = ops[BARRIER_OP_INIT_PRIMASK] != 0;
}

fn prop_barrier_no_state_change(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.r[..13] != post.reg.r[..13] {
        return Err(PropFailure::new("barrier must not modify any GPR"));
    }
    if pre.reg.sp_main() != post.reg.sp_main() || pre.reg.sp_process() != post.reg.sp_process() {
        return Err(PropFailure::new("barrier must not modify SP"));
    }
    if pre.reg.lr() != post.reg.lr() {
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
        // hw2[3:0] is the option field (variable); base zeroes those
        // bits so the matcher's derived mask leaves them free.
        base: 0x8F40_F3BF,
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
        base: 0x8F50_F3BF,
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
        base: 0x8F60_F3BF,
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
