use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 21 — Thumb-16 SP-relative / PC-relative ADR family
// ---------------------------------------------------------------------------
//
// Five specs that compute or update SP/PC-relative values:
//
// | Mnemonic     | Base   | Operation                                        |
// |--------------|--------|--------------------------------------------------|
// | ADR          | 0xA000 | Rd = (Align(PC, 4) + 4) + imm8 * 4               |
// | ADD_SP_IMM8  | 0xA800 | Rd = SP + imm8 * 4                               |
// | ADJUST_SP_ADD| 0xB000 | SP = SP + imm7 * 4                               |
// | ADJUST_SP_SUB| 0xB080 | SP = SP - imm7 * 4                               |
// | STR_SP_IMM8  | 0x9000 | memory[SP + imm8 * 4] = Rt                       |
//
// All five share:
// - No flag side effects
// - PC += 2
// - r0..r12 (other than the destination Rd) unchanged
//
// SP changes are observed via Custom properties because the framework
// has no `SpEq` typed variant. The pattern is similar to the system/hint
// specs that use Custom checks for `wfe_requested` etc.
//
// # SP routing (CONTROL.SPSEL agnostic)
//
// All setup helpers and properties go through `state.reg.sp()` /
// `state.reg.set_sp(...)` rather than touching `sp_main` directly,
// so the specs are correct under both MSP and PSP. The "preserves *
// SP" properties pin down which bank can move:
// - read-only specs (ADR, ADD_SP_IMM8, STR_SP_IMM8) require both
//   banks unchanged
// - ADJUST_SP_* specs allow the *active* bank to move and require
//   the inactive bank to stay put
//
// # SP placement
//
// `init_rp2040_state()` sets the active SP to `RAM_BASE + 0x4000`
// (default mode is Thread+MSP, so `sp_main`). For ADR / ADD_SP_IMM8
// the SP value just becomes a register-stored result — it doesn't
// have to point at valid memory. For ADJUST_SP_*, setup re-anchors
// the active SP at `pc + 0x2000` so a SUB by `imm7 * 4` (max 508
// bytes) stays safely inside the 16 KiB runner window. STR_SP_IMM8
// uses the same anchor so `SP + imm8 * 4` (max 1020 bytes) stays
// in-window, then verifies the bus.
//
// # ADR PC formula
//
// ARM's `Adr` (T1) computes `Rd = (Align(PC + 4, 4)) + imm8 * 4`.
// Since `PC` (state.pc in our representation) holds the *current*
// instruction's address (RP2040 convention) and instructions are
// halfword-aligned, `PC + 4` is also halfword-aligned but may not
// be word-aligned. `Align(PC + 4, 4) = (PC + 4) & !3` strips the
// halfword bit when present.

const ADR_OP_RD: usize = 0;
const ADR_OP_IMM8: usize = 1;

const ADR_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const ADR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

fn setup_noop(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_adr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[ADR_OP_RD] as usize;
    let imm8 = ops[ADR_OP_IMM8] as u32;
    // ARM ARM A8.8.13 ADR (T1):
    //   result = Align(PC, 4) + imm8 * 4 where PC is the architectural
    //   PC value (= current instruction address + 4).
    let expected = pre.reg.literal_base_pc().wrapping_add(imm8 * 4);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "ADR Rd != Align(PC + 4, 4) + imm8 * 4 (PC-relative result mismatch)",
        ))
    }
}

/// Both stack-pointer banks unchanged. Used by read-only specs
/// (ADR, ADD_SP_IMM8, STR_SP_IMM8) — neither MSP nor PSP should be
/// touched, regardless of which one CONTROL.SPSEL selected as active.
fn prop_sp_both_banks_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.sp_main == post.reg.sp_main && pre.reg.sp_process == post.reg.sp_process {
        Ok(())
    } else {
        Err(PropFailure::new("SP must not change (either bank)"))
    }
}

const ADR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == Align(PC + 4, 4) + imm8 * 4",
        check: PropertyCheck::Custom(prop_adr_result),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sp_both_banks_unchanged),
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
];

pub const ADR: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADR (Thumb-16, T1)",
    encoding: Encoding {
        base: 0x0000_A000,
        width: 2,
        operand_fields: ADR_FIELDS,
    },
    operands: ADR_OPERANDS,
    setup: setup_noop,
    execute: execute_thumb16,
    properties: ADR_PROPERTIES,
};

// ===================== ADD Rd, SP, #imm8 (T1) =====================
//
// Same encoding shape as ADR (Rd[10:8], imm8[7:0]), base 0xA800.
// `Rd = SP + imm8 * 4`. SP itself unchanged.

fn prop_add_sp_imm_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let imm8 = ops[1] as u32;
    // Use the *active* SP (state.reg.sp() routes via CONTROL.SPSEL +
    // ExecMode), so the spec stays correct under both MSP and PSP.
    let expected = pre.reg.sp().wrapping_add(imm8 * 4);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADD Rd, SP, #imm8 result mismatch"))
    }
}

const ADD_SP_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == SP + imm8 * 4",
        check: PropertyCheck::Custom(prop_add_sp_imm_result),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sp_both_banks_unchanged),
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
];

pub const ADD_SP_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD Rd, SP, #imm8 (Thumb-16, T1)",
    encoding: Encoding {
        base: 0x0000_A800,
        width: 2,
        operand_fields: ADR_FIELDS, // identical to ADR's [Rd[10:8], imm8[7:0]]
    },
    operands: ADR_OPERANDS,
    setup: setup_noop,
    execute: execute_thumb16,
    properties: ADD_SP_IMM8_PROPERTIES,
};

// ===================== ADD/SUB SP, #imm7 (AdjustSpAdd / Sub) =====================
//
// `1011 0000 0 imm7[6:0]` (ADD) → 0xB000
// `1011 0000 1 imm7[6:0]` (SUB) → 0xB080
//
// SP = SP +/- imm7 * 4. Single 7-bit operand. No GPR write.
//
// We override SP in setup to `RAM_BASE + 0x2000` (mid-window) so any
// +/- (imm7 * 4) up to +/- 508 bytes stays well inside the 16 KiB
// runner window — keeps the post-SP a valid pointer that future
// memory-touching specs could reuse without bus errors.

const ADJUST_SP_IMM7: usize = 0;

const ADJUST_SP_FIELDS: &[OperandField] = &[OperandField {
    name: "imm7",
    bits: &[BitRange { lsb: 0, width: 7 }],
}];

const ADJUST_SP_OPERANDS: &[OperandDef] = &[OperandDef {
    name: "imm7",
    kind: OperandKind::Immediate { min: 0, max: 127 },
}];

/// Anchor SP at the middle of the runner RAM window before adjust ops.
const ADJUST_SP_BASE_OFFSET: u32 = 0x2000;

fn setup_adjust_sp(state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {
    let new_sp = state.reg.pc.wrapping_add(ADJUST_SP_BASE_OFFSET);
    state.reg.set_sp(new_sp);
}

fn prop_adjust_sp_add_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let imm7 = ops[ADJUST_SP_IMM7] as u32;
    let expected = pre.reg.sp().wrapping_add(imm7 * 4);
    if post.reg.sp() == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADD SP, #imm7 result mismatch"))
    }
}

fn prop_adjust_sp_sub_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let imm7 = ops[ADJUST_SP_IMM7] as u32;
    let expected = pre.reg.sp().wrapping_sub(imm7 * 4);
    if post.reg.sp() == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SUB SP, #imm7 result mismatch"))
    }
}

fn prop_all_gpr_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.r != post.reg.r {
        Err(PropFailure::new(
            "ADD/SUB SP, #imm7 must not modify any GPR (r0..r12)",
        ))
    } else {
        Ok(())
    }
}

/// The SP bank *not* selected by CONTROL.SPSEL must not change. Used
/// by ADJUST_SP_* (which adjust only the active bank). Reading the
/// pre-state's CONTROL+mode tells us which bank is active; the other
/// is required to be untouched.
fn prop_inactive_sp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    let active_is_msp =
        pre.reg.mode == crate::cpu::state::ExecMode::Handler || pre.reg.control & 0x02 == 0;
    if active_is_msp {
        if pre.reg.sp_process != post.reg.sp_process {
            return Err(PropFailure::new(
                "ADJUST SP must not change SP_process when MSP is active",
            ));
        }
    } else if pre.reg.sp_main != post.reg.sp_main {
        return Err(PropFailure::new(
            "ADJUST SP must not change SP_main when PSP is active",
        ));
    }
    Ok(())
}

const ADJUST_SP_ADD_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "SP_main == SP + imm7 * 4",
        check: PropertyCheck::Custom(prop_adjust_sp_add_result),
    },
    Property {
        name: "Inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
    },
    Property {
        name: "r0..r12 unchanged",
        check: PropertyCheck::Custom(prop_all_gpr_unchanged),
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
];

const ADJUST_SP_SUB_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "SP_main == SP - imm7 * 4",
        check: PropertyCheck::Custom(prop_adjust_sp_sub_result),
    },
    Property {
        name: "Inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
    },
    Property {
        name: "r0..r12 unchanged",
        check: PropertyCheck::Custom(prop_all_gpr_unchanged),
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
];

pub const ADJUST_SP_ADD: InstructionSpec<CpuState> = InstructionSpec {
    name: "ADD SP, #imm7 (Thumb-16, T2)",
    encoding: Encoding {
        base: 0x0000_B000,
        width: 2,
        operand_fields: ADJUST_SP_FIELDS,
    },
    operands: ADJUST_SP_OPERANDS,
    setup: setup_adjust_sp,
    execute: execute_thumb16,
    properties: ADJUST_SP_ADD_PROPERTIES,
};

pub const ADJUST_SP_SUB: InstructionSpec<CpuState> = InstructionSpec {
    name: "SUB SP, #imm7 (Thumb-16, T1)",
    encoding: Encoding {
        base: 0x0000_B080,
        width: 2,
        operand_fields: ADJUST_SP_FIELDS,
    },
    operands: ADJUST_SP_OPERANDS,
    setup: setup_adjust_sp,
    execute: execute_thumb16,
    properties: ADJUST_SP_SUB_PROPERTIES,
};

// ===================== STR Rt, [SP, #imm8] =====================
//
// `10010 Rt[2:0] imm8[7:0]` → base 0x9000.
// `memory[SP + imm8 * 4] = Rt`. SP / GPRs / flags unchanged, PC += 2.
//
// Setup overrides SP to a mid-window position so any imm8 in [0, 255]
// keeps `SP + imm8 * 4` inside the runner RAM window (max offset 1020
// bytes). Bus property verifies the stored word at the effective
// address.

const STR_SP_OP_RT: usize = 0;
const STR_SP_OP_IMM8: usize = 1;
const STR_SP_OP_INIT_RT: usize = 2;

const STR_SP_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const STR_SP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

/// SP base offset for STR_SP setup. Chosen so SP + 255 * 4 = SP + 0x3FC
/// stays inside the 16 KiB RAM window when SP is anchored mid-window.
const STR_SP_BASE_OFFSET: u32 = 0x2000;

fn setup_str_sp(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[STR_SP_OP_RT] as usize;
    let init_rt = ops[STR_SP_OP_INIT_RT] as u32;
    state.reg.r[rt] = init_rt;
    let new_sp = state.reg.pc.wrapping_add(STR_SP_BASE_OFFSET);
    state.reg.set_sp(new_sp);
}

fn prop_str_sp_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let imm8 = ops[STR_SP_OP_IMM8] as u32;
    let init_rt = ops[STR_SP_OP_INIT_RT] as u32;
    let addr = pre.reg.sp().wrapping_add(imm8 * 4);
    let actual = post_bus.peek_u32(addr);
    if actual == init_rt {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR Rt, [SP, #imm8] memory != init_Rt (store mismatch)",
        ))
    }
}

const STR_SP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_sp_both_banks_unchanged),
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
];

pub const STR_SP_IMM8_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[SP + imm8 * 4] == Rt",
    check: prop_str_sp_mem_written,
}];

pub const STR_SP_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR Rt, [SP, #imm8] (Thumb-16, T2)",
    encoding: Encoding {
        base: 0x0000_9000,
        width: 2,
        operand_fields: STR_SP_FIELDS,
    },
    operands: STR_SP_OPERANDS,
    setup: setup_str_sp,
    execute: execute_thumb16,
    properties: STR_SP_PROPERTIES,
};
