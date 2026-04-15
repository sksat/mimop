use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 12 — Thumb-16 LDR Rt, [Rn, #imm5] (T1)
// ---------------------------------------------------------------------------
//
// First memory-touching Layer 1 spec. Encoding:
// `01101 imm5[5] Rn[3] Rt[3]` → base 0x6800 (top5 = 0b01101,
// decode.rs:474-484 `is_load=true`). Effective address is
// `Rn + imm5 * 4` (word-aligned, 32-bit access). Operation:
// `Rt = memory[Rn + imm5 * 4]; Rn unchanged (unless Rt == Rn);
//  NZCV unchanged; PC += 2`.
//
// # New shape: memory-seeding setup
//
// This is the first Phase S-2 spec whose setup writes to the
// `MockBus` via the environment operand `init_mem_value`. The
// runner already passes `&mut MockBus` to `SetupFn<S>`, so the
// spec can pre-populate the effective address before execute runs.
// No framework extension needed for loads — the loaded value is
// determined entirely by `init_mem_value` which the property
// already knows from the operand slice.
//
// Stores (STR / STRB / STRH) are a **different** shape: verifying
// that the instruction wrote to memory requires *post-bus*
// observation, which the current property signature
// (`fn(&S, &S, &[u64])`) cannot express. Store specs will be added
// in a follow-up step after the runner is extended to snapshot the
// pre- and post-execute bus state.
//
// # Rn base placement
//
// The runner's `init_rp2040_state()` helper sets `pc` to the base
// of the MockBus RAM window (`RUNNER_RAM_BASE = 0x2000_0000`,
// `RUNNER_RAM_SIZE = 0x4000`). The instruction word occupies
// bytes `[pc, pc+2)` there. Setup places `Rn = pc + 0x1000`,
// putting the effective address `Rn + imm5*4` for any `imm5 ∈
// [0, 31]` in the range `[pc+0x1000, pc+0x107C]` — well away from
// the fetch window and safely inside the 16 KiB RAM window.
//
// # Aliasing (Rt == Rn)
//
// ARM ARM A8.8.62 declares `LDR (immediate) T1` UNPREDICTABLE when
// `t == n`, but RP2040's implementation does the natural thing:
// the load completes first, then the shared register is written
// with the loaded value. Our "result == loaded value" property
// holds under aliasing. The "Rn unchanged" property is skipped
// when `rt == rn` (the shared physical register visibly contains
// `init_mem_value` post-execute, not `rn_base`).

// Operand slice indices for LDR_IMM5 (`[Rt, Rn, imm5, init_mem_value]`).
// Named constants future-proof the setup/property helpers against
// operand-order reshuffling.
const LDR_IMM5_OP_RT: usize = 0;
const LDR_IMM5_OP_RN: usize = 1;
const LDR_IMM5_OP_IMM5: usize = 2;
const LDR_IMM5_OP_INIT_MEM: usize = 3;

/// Byte offset from `state.reg.pc` at which setup anchors the base
/// register `Rn`. Chosen so that `Rn + imm5*4` for any `imm5 ∈ [0,
/// 31]` lands well clear of the instruction word at `pc` and stays
/// safely inside the runner's 16 KiB RAM window (`pc + 0x107C` is
/// the maximum effective address; the window runs to `pc + 0x4000`).
const LDR_IMM5_RN_BASE_OFFSET: u32 = 0x1000;

/// Setup for LDR Rt, [Rn, #imm5]: seed Rn with a safe base
/// (`pc + LDR_IMM5_RN_BASE_OFFSET`) and pre-write `init_mem_value`
/// at the effective address the instruction will read.
fn setup_ldr_imm5(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[LDR_IMM5_OP_RN] as usize;
    let imm5 = ops[LDR_IMM5_OP_IMM5] as u32;
    let init_mem_value = ops[LDR_IMM5_OP_INIT_MEM] as u32;

    // Anchor the base register at `pc + LDR_IMM5_RN_BASE_OFFSET`. The
    // runner sets pc to the RAM window base before calling setup, so
    // this lands well clear of the instruction word while staying
    // inside the window.
    let rn_base = state.reg.pc.wrapping_add(LDR_IMM5_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;

    let effective_addr = rn_base.wrapping_add(imm5 * 4);
    // Explicit window invariant: the effective address is at most
    // `pc + LDR_IMM5_RN_BASE_OFFSET + 31 * 4 = pc + 0x107C`, well
    // inside the runner's 16 KiB RAM window at `pc`. Word alignment
    // is also guaranteed: `rn_base` and `imm5*4` are both 4-byte
    // aligned. A failure here indicates the runner's RAM window
    // shrank below 0x1080 bytes or the base offset convention changed.
    debug_assert!(
        (effective_addr - state.reg.pc) < 0x1080,
        "setup_ldr_imm5: effective_addr outside expected 16 KiB RAM window"
    );
    debug_assert_eq!(
        effective_addr % 4,
        0,
        "setup_ldr_imm5: effective_addr must be word-aligned"
    );
    bus.write32(&(), effective_addr, init_mem_value)
        .expect("setup_ldr_imm5: MockBus write32 inside the RAM window must succeed");
}

fn prop_ldr_imm5_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[LDR_IMM5_OP_RT] as usize;
    let init_mem_value = ops[LDR_IMM5_OP_INIT_MEM] as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR imm5 Rt != memory[Rn + imm5*4] (result mismatch)",
        ))
    }
}

/// `Rn` must be unchanged by LDR imm5, *except* when `Rt == Rn` —
/// ARM declares that case UNPREDICTABLE, and RP2040 writes the
/// loaded value into the shared register. The property silently
/// passes in the aliased case; `prop_ldr_imm5_result` still
/// provides coverage (the loaded value is asserted regardless).
fn prop_ldr_imm5_rn_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[LDR_IMM5_OP_RT] as usize;
    let rn = ops[LDR_IMM5_OP_RN] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new("LDR imm5 must not modify Rn (Rt != Rn)"))
    }
}

const LDR_IMM5_ENCODING: Encoding = Encoding {
    base: 0x0000_6800,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rt",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
        OperandField {
            name: "imm5",
            bits: &[BitRange { lsb: 6, width: 5 }],
        },
    ],
};

const LDR_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    // Environment operand: the u32 value that setup pre-writes at
    // the effective address `Rn + imm5*4`. This is the value the
    // property expects to see in `Rt` post-execute.
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const LDR_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Rn + imm5*4]",
        check: PropertyCheck::Custom(prop_ldr_imm5_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_ldr_imm5_rn_unchanged),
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

/// RP2040 Thumb-16 `LDR Rt, [Rn, #imm5]` (T1) specification.
///
/// First memory-touching Phase S-2 spec. Setup pre-writes the
/// expected value to the bus; the property asserts `Rt` received
/// it. Flags and (when `Rt != Rn`) `Rn` are unchanged.
pub const LDR_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, imm5)",
    encoding: LDR_IMM5_ENCODING,
    operands: LDR_IMM5_OPERANDS,
    setup: setup_ldr_imm5,
    execute: execute_thumb16,
    properties: LDR_IMM5_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 13 — LDR literal + LDR [SP, #imm8]
// ---------------------------------------------------------------------------
//
// Two more load variants using the memory-seeding setup pattern from
// Step 12. Both share the Rt + imm8 encoding field layout, and both
// have no explicit base register in the encoding — the base is
// implicit (PC for literal, SP for SP-relative).
//
// Encoding field layout (shared by LDR literal and LDR SP-relative):
//   `Rt` at bits [10:8] (3 bits), `imm8` at bits [7:0] (8 bits).
// This differs from LDR imm5's `Rt` at [2:0] and `Rn` at [5:3].
const LDR_PC_SP_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "imm8",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

/// Operand layout for LDR literal and LDR SP-relative:
/// `[Rt(encoded), imm8(encoded), init_mem_value(env)]`.
/// No explicit base register operand — the base is implicit (PC or
/// SP), so only one environment operand (the loaded-value seed) is
/// needed. This is simpler than LDR imm5's 4-operand layout.
const LDR_PC_SP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm8",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

// Operand indices for LDR literal / LDR SP-relative.
const LDR_PC_SP_OP_RT: usize = 0;
const LDR_PC_SP_OP_IMM8: usize = 1;
const LDR_PC_SP_OP_INIT_MEM: usize = 2;

// ---------------------------------------------------------------------------
// LDR Rt, [PC, #imm8] (Thumb-16 T1) — literal (PC-relative)
// ---------------------------------------------------------------------------
//
// Encoding: `01001 Rt[3] imm8[8]` → base 0x4800. Effective address:
// `Align(PC+4, 4) + imm8 * 4` (ARM ARM A8.8.63). The Thumb pipeline
// offset `PC+4` is the "architectural PC" (2 instructions ahead);
// the alignment mask (`& !3`) makes the base word-aligned regardless
// of the instruction's halfword alignment.
//
// In the runner, `state.reg.pc = RUNNER_RAM_BASE` (always
// word-aligned), so `base_pc = pc + 4 & !3 = pc + 4`. Max
// effective_addr = `pc + 4 + 255*4 = pc + 1024`, safely inside the
// 16 KiB RAM window.

/// Setup for LDR literal: pre-write `init_mem_value` at the
/// effective address `Align(PC+4, 4) + imm8*4`. No register is
/// seeded — the base is implicit PC.
fn setup_ldr_literal(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm8 = ops[LDR_PC_SP_OP_IMM8] as u32;
    let init_mem_value = ops[LDR_PC_SP_OP_INIT_MEM] as u32;

    // Mirror the SUT's `literal_base_pc()` formula.
    let base_pc = state.reg.pc.wrapping_add(4) & !3;
    let effective_addr = base_pc.wrapping_add(imm8 * 4);

    debug_assert!(
        (effective_addr - state.reg.pc) < 0x4000,
        "setup_ldr_literal: effective_addr outside RAM window"
    );
    debug_assert_eq!(
        effective_addr % 4,
        0,
        "setup_ldr_literal: effective_addr must be word-aligned"
    );
    bus.write32(&(), effective_addr, init_mem_value)
        .expect("setup_ldr_literal: MockBus write32 must succeed");
}

fn prop_ldr_literal_result(
    _pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[LDR_PC_SP_OP_RT] as usize;
    let init_mem_value = ops[LDR_PC_SP_OP_INIT_MEM] as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDR literal Rt != memory[Align(PC+4,4) + imm8*4]",
        ))
    }
}

const LDR_LITERAL_ENCODING: Encoding = Encoding {
    base: 0x0000_4800,
    width: 2,
    operand_fields: LDR_PC_SP_FIELDS,
};

const LDR_LITERAL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Align(PC+4,4) + imm8*4]",
        check: PropertyCheck::Custom(prop_ldr_literal_result),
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

/// RP2040 Thumb-16 `LDR Rt, [PC, #imm8]` (T1, literal) spec.
///
/// PC-relative 32-bit load. Setup pre-writes the expected value at
/// `Align(PC+4, 4) + imm8*4`. Flags are untouched.
pub const LDR_LITERAL: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, literal)",
    encoding: LDR_LITERAL_ENCODING,
    operands: LDR_PC_SP_OPERANDS,
    setup: setup_ldr_literal,
    execute: execute_thumb16,
    properties: LDR_LITERAL_PROPERTIES,
};

// ---------------------------------------------------------------------------
// LDR Rt, [SP, #imm8] (Thumb-16 T2) — SP-relative
// ---------------------------------------------------------------------------
//
// Encoding: `10011 Rt[3] imm8[8]` → base 0x9800. Effective address:
// `SP + imm8 * 4` (ARM ARM A8.8.64). SP is read via
// `state.sp()` which returns `sp_main` in Thread mode with
// CONTROL.SPSEL = 0 (the default CpuState configuration).
//
// # SP override
//
// `init_rp2040_state()` sets `sp_main = RUNNER_RAM_BASE + 0x4000`,
// which is the **top** of the 16 KiB MockBus window — any
// `SP + imm8*4` with imm8 > 0 would access out-of-bounds memory.
// Setup must override SP to a safe interior base. We choose
// `pc + 0x2000` (halfway through the window); the maximum effective
// address is then `pc + 0x2000 + 255*4 = pc + 0x23FC`, safely
// inside the window.

/// Byte offset from `state.reg.pc` at which setup anchors SP for
/// the LDR SP-relative spec.
const LDR_SP_BASE_OFFSET: u32 = 0x2000;

/// Setup for LDR Rt, [SP, #imm8]: override SP to a safe base
/// (`pc + LDR_SP_BASE_OFFSET`) and pre-write `init_mem_value` at
/// the effective address.
fn setup_ldr_sp_imm8(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let imm8 = ops[LDR_PC_SP_OP_IMM8] as u32;
    let init_mem_value = ops[LDR_PC_SP_OP_INIT_MEM] as u32;

    let sp_base = state.reg.pc.wrapping_add(LDR_SP_BASE_OFFSET);
    state.reg.sp_main = sp_base;

    let effective_addr = sp_base.wrapping_add(imm8 * 4);
    debug_assert!(
        (effective_addr - state.reg.pc) < 0x4000,
        "setup_ldr_sp_imm8: effective_addr outside RAM window"
    );
    debug_assert_eq!(
        effective_addr % 4,
        0,
        "setup_ldr_sp_imm8: effective_addr must be word-aligned"
    );
    bus.write32(&(), effective_addr, init_mem_value)
        .expect("setup_ldr_sp_imm8: MockBus write32 must succeed");
}

fn prop_ldr_sp_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[LDR_PC_SP_OP_RT] as usize;
    let init_mem_value = ops[LDR_PC_SP_OP_INIT_MEM] as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new("LDR [SP] Rt != memory[SP + imm8*4]"))
    }
}

/// SP must not be modified by LDR SP-relative. Rt is in 0..7, so
/// `write_reg(rt, value)` writes r[rt] (a GPR), never SP (r13).
fn prop_ldr_sp_sp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if post.reg.sp() == pre.reg.sp() {
        Ok(())
    } else {
        Err(PropFailure::new("LDR [SP] must not modify SP"))
    }
}

const LDR_SP_IMM8_ENCODING: Encoding = Encoding {
    base: 0x0000_9800,
    width: 2,
    operand_fields: LDR_PC_SP_FIELDS,
};

const LDR_SP_IMM8_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[SP + imm8*4]",
        check: PropertyCheck::Custom(prop_ldr_sp_result),
    },
    Property {
        name: "SP unchanged",
        check: PropertyCheck::Custom(prop_ldr_sp_sp_unchanged),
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

/// RP2040 Thumb-16 `LDR Rt, [SP, #imm8]` (T2) specification.
///
/// SP-relative 32-bit load. Setup overrides SP to a safe base
/// inside the RAM window and pre-writes the expected value at
/// `SP + imm8*4`. SP is verified unchanged post-execute.
pub const LDR_SP_IMM8: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, SP+imm8)",
    encoding: LDR_SP_IMM8_ENCODING,
    operands: LDR_PC_SP_OPERANDS,
    setup: setup_ldr_sp_imm8,
    execute: execute_thumb16,
    properties: LDR_SP_IMM8_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 15 — STR Rt, [Rn, #imm5] (T1, first store spec)
// ---------------------------------------------------------------------------
//
// Encoding: `01100 imm5[5] Rn[3] Rt[3]` → base 0x6000 (decode.rs
// line 474, `is_load = false`). Effective address: `Rn + imm5*4`.
// Operation: `memory[Rn + imm5*4] = Rt`. No registers or flags
// modified. PC += 2.
//
// # First store spec — bus-observing properties
//
// Loads (LDR) surface their result in `Rt`, testable with the
// existing state-only `PropertyCheckFn<S>`. Stores write to memory,
// invisible to `fn(&S, &S, &[u64])`. Step 15 introduces
// [`BusProperty<S>`] (sidecar to `InstructionSpec`, checked by
// `testkit::properties::run_with_bus`) whose check function receives
// the post-execute `&MockBus` and can `peek_u32` the stored value.
// The sidecar approach avoids touching all existing specs.
//
// # Aliasing (Rt == Rn)
//
// STR reads both Rt and Rn *before* writing memory. When Rt == Rn,
// the stored value equals the base register value (= `rn_base`, not
// `init_Rt`). Setup writes Rn LAST so the shared register holds
// `rn_base` under aliasing, and the bus property expects `pre.r[rt]`
// (= `rn_base` after last-write-wins) as the stored value.

/// Byte offset from `pc` for the Rn anchor (same as LDR_IMM5).
const STR_IMM5_RN_BASE_OFFSET: u32 = 0x1000;

// Operand slice indices for STR_IMM5 (`[Rt, Rn, imm5, init_Rt]`).
const STR_IMM5_OP_RT: usize = 0;
const STR_IMM5_OP_RN: usize = 1;
const STR_IMM5_OP_IMM5: usize = 2;
const STR_IMM5_OP_INIT_RT: usize = 3;

/// Setup for STR Rt, [Rn, #imm5]: seed `Rt` with `init_Rt` and
/// anchor `Rn` at `pc + STR_IMM5_RN_BASE_OFFSET`. **Rn is written
/// last** so that when `Rt == Rn`, the register holds `rn_base`
/// (= the address base), ensuring the effective address is safe.
fn setup_str_imm5(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[STR_IMM5_OP_RT] as usize;
    let rn = ops[STR_IMM5_OP_RN] as usize;
    let imm5 = ops[STR_IMM5_OP_IMM5] as u32;
    let init_rt = ops[STR_IMM5_OP_INIT_RT] as u32;

    // Write Rt first, then Rn. If Rt == Rn, Rn's write wins.
    state.reg.r[rt] = init_rt;

    let rn_base = state.reg.pc.wrapping_add(STR_IMM5_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;

    let effective_addr = rn_base.wrapping_add(imm5 * 4);
    debug_assert!(
        (effective_addr - state.reg.pc) < 0x1080,
        "setup_str_imm5: effective_addr outside expected RAM region"
    );
    debug_assert_eq!(
        effective_addr % 4,
        0,
        "setup_str_imm5: effective_addr must be word-aligned"
    );
}

/// **Bus-observing property**: memory at `Rn + imm5*4` must contain
/// the value that was in `Rt` at execute time.
///
/// When `Rt == Rn`, setup wrote `rn_base` to the shared register
/// (Rn was written last), so the stored value is `rn_base`
/// (not `init_Rt`). The property reads `pre.r[rt]` (the post-setup
/// snapshot, which reflects the last-write-wins result) so the
/// aliasing case is handled uniformly.
fn prop_str_imm5_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[STR_IMM5_OP_RT] as usize;
    let rn = ops[STR_IMM5_OP_RN] as usize;
    let imm5 = ops[STR_IMM5_OP_IMM5] as u32;

    let rn_base = pre.reg.r[rn];
    let effective_addr = rn_base.wrapping_add(imm5 * 4);
    let expected_stored = pre.reg.r[rt];

    let actual = post_bus.peek_u32(effective_addr);
    if actual == expected_stored {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR imm5 memory[Rn + imm5*4] != Rt (store mismatch)",
        ))
    }
}

const STR_IMM5_ENCODING: Encoding = Encoding {
    base: 0x0000_6000,
    width: 2,
    operand_fields: &[
        OperandField {
            name: "Rt",
            bits: &[BitRange { lsb: 0, width: 3 }],
        },
        OperandField {
            name: "Rn",
            bits: &[BitRange { lsb: 3, width: 3 }],
        },
        OperandField {
            name: "imm5",
            bits: &[BitRange { lsb: 6, width: 5 }],
        },
    ],
};

const STR_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STR_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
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

/// Bus-observing properties for STR_IMM5, passed to `run_with_bus`.
pub const STR_IMM5_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + imm5*4] == Rt",
    check: prop_str_imm5_mem_written,
}];

/// RP2040 Thumb-16 `STR Rt, [Rn, #imm5]` (T1) specification.
///
/// First store spec. State properties (registers, flags, PC) are in
/// `STR_IMM5.properties`; the memory write verification is in
/// [`STR_IMM5_BUS_PROPERTIES`] (sidecar, passed to
/// [`run_with_bus`]).
pub const STR_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR (Thumb-16, imm5)",
    encoding: STR_IMM5_ENCODING,
    operands: STR_IMM5_OPERANDS,
    setup: setup_str_imm5,
    execute: execute_thumb16,
    properties: STR_IMM5_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 16 — LDRB/STRB/LDRH/STRH Rt, [Rn, #imm5]
// ---------------------------------------------------------------------------
//
// Byte and halfword immediate-offset load/store variants. All four
// share the same encoding field layout as LDR/STR imm5
// (`Rt[2:0] Rn[5:3] imm5[10:6]`) but differ in:
//
// | Mnemonic | Base   | Scaling | Width  |
// |----------|--------|---------|--------|
// | STRB     | 0x7000 | ×1     | 1 byte |
// | LDRB     | 0x7800 | ×1     | 1 byte |
// | STRH     | 0x8000 | ×2     | 2 bytes|
// | LDRH     | 0x8800 | ×2     | 2 bytes|
//
// Loads zero-extend to 32 bits. Stores truncate Rt to the access
// width. No flags touched. PC += 2. Rn unchanged (except LDRB/LDRH
// when Rt == Rn — UNPREDICTABLE, handled with early-return).

/// Shared encoding field layout for all byte/halfword imm5 variants.
/// Same positions as word-form LDR/STR but with different bases.
const LDST_BH_IMM5_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
    OperandField {
        name: "imm5",
        bits: &[BitRange { lsb: 6, width: 5 }],
    },
];

/// Operand indices (shared by all 4 variants).
const BH_OP_RT: usize = 0;
const BH_OP_RN: usize = 1;
const BH_OP_IMM5: usize = 2;
const BH_OP_ENV: usize = 3; // init_mem_value (loads) or init_Rt (stores)

/// Rn base offset from `pc` (same as LDR/STR imm5).
const BH_RN_BASE_OFFSET: u32 = 0x1000;

// --- Shared property helpers (reused across all 4 variants) ---

fn prop_bh_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "Rn must not change (load/store byte/half)",
        ))
    }
}

// ===================== LDRB Rt, [Rn, #imm5] (T1) =====================
//
// Encoding: `01111 imm5[5] Rn[3] Rt[3]` → base 0x7800.
// Address: `Rn + imm5` (byte offset, no scaling).
// Result: `Rt = zero_extend(memory_byte)`.

fn setup_ldrb_imm5(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[BH_OP_RN] as usize;
    let imm5 = ops[BH_OP_IMM5] as u32;
    let init_mem = ops[BH_OP_ENV] as u8;
    let rn_base = state.reg.pc.wrapping_add(BH_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm5);
    bus.write8(&(), addr, init_mem)
        .expect("setup_ldrb_imm5: MockBus write8 must succeed");
}

fn prop_ldrb_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let init_mem = ops[BH_OP_ENV] as u32; // zero-extended u8 → u32
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDRB Rt != zero_extend(memory_byte)"))
    }
}

const LDRB_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
];

const LDRB_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(byte)",
        check: PropertyCheck::Custom(prop_ldrb_result),
    },
    Property {
        name: "Rn unchanged (unless Rt==Rn)",
        check: PropertyCheck::Custom(prop_bh_rn_unchanged_unless_aliased),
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

pub const LDRB_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB (Thumb-16, imm5)",
    encoding: Encoding {
        base: 0x0000_7800,
        width: 2,
        operand_fields: LDST_BH_IMM5_FIELDS,
    },
    operands: LDRB_IMM5_OPERANDS,
    setup: setup_ldrb_imm5,
    execute: execute_thumb16,
    properties: LDRB_IMM5_PROPERTIES,
};

// ===================== STRB Rt, [Rn, #imm5] (T1) =====================
//
// Encoding: `01110 imm5[5] Rn[3] Rt[3]` → base 0x7000.
// Address: `Rn + imm5` (byte offset, no scaling).
// Stores low byte of Rt: `memory_byte[addr] = Rt & 0xFF`.

fn setup_strb_imm5(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    let init_rt = ops[BH_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(BH_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base; // Rn last (aliasing safety)
}

fn prop_strb_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    let imm5 = ops[BH_OP_IMM5] as u32;
    let rn_base = pre.reg.r[rn];
    let addr = rn_base.wrapping_add(imm5);
    let expected = (pre.reg.r[rt] & 0xFF) as u8;
    let actual = post_bus.peek_u8(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRB memory_byte != Rt & 0xFF"))
    }
}

const STRB_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STRB_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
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

pub const STRB_IMM5_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_byte == Rt & 0xFF",
    check: prop_strb_mem_written,
}];

pub const STRB_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB (Thumb-16, imm5)",
    encoding: Encoding {
        base: 0x0000_7000,
        width: 2,
        operand_fields: LDST_BH_IMM5_FIELDS,
    },
    operands: STRB_IMM5_OPERANDS,
    setup: setup_strb_imm5,
    execute: execute_thumb16,
    properties: STRB_IMM5_PROPERTIES,
};

// ===================== LDRH Rt, [Rn, #imm5] (T1) =====================
//
// Encoding: `10001 imm5[5] Rn[3] Rt[3]` → base 0x8800.
// Address: `Rn + imm5*2` (halfword scaling).
// Result: `Rt = zero_extend(memory_halfword)`.

fn setup_ldrh_imm5(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[BH_OP_RN] as usize;
    let imm5 = ops[BH_OP_IMM5] as u32;
    let init_mem = ops[BH_OP_ENV] as u16;
    let rn_base = state.reg.pc.wrapping_add(BH_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base;
    let addr = rn_base.wrapping_add(imm5 * 2);
    bus.write16(&(), addr, init_mem)
        .expect("setup_ldrh_imm5: MockBus write16 must succeed");
}

fn prop_ldrh_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let init_mem = ops[BH_OP_ENV] as u32; // zero-extended u16 → u32
    if post.reg.r[rt] == init_mem {
        Ok(())
    } else {
        Err(PropFailure::new("LDRH Rt != zero_extend(memory_halfword)"))
    }
}

const LDRH_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate { min: 0, max: 65535 },
    },
];

const LDRH_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(halfword)",
        check: PropertyCheck::Custom(prop_ldrh_result),
    },
    Property {
        name: "Rn unchanged (unless Rt==Rn)",
        check: PropertyCheck::Custom(prop_bh_rn_unchanged_unless_aliased),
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

pub const LDRH_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH (Thumb-16, imm5)",
    encoding: Encoding {
        base: 0x0000_8800,
        width: 2,
        operand_fields: LDST_BH_IMM5_FIELDS,
    },
    operands: LDRH_IMM5_OPERANDS,
    setup: setup_ldrh_imm5,
    execute: execute_thumb16,
    properties: LDRH_IMM5_PROPERTIES,
};

// ===================== STRH Rt, [Rn, #imm5] (T1) =====================
//
// Encoding: `10000 imm5[5] Rn[3] Rt[3]` → base 0x8000.
// Address: `Rn + imm5*2` (halfword scaling).
// Stores low halfword of Rt: `memory_half[addr] = Rt & 0xFFFF`.

fn setup_strh_imm5(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    let init_rt = ops[BH_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    let rn_base = state.reg.pc.wrapping_add(BH_RN_BASE_OFFSET);
    state.reg.r[rn] = rn_base; // Rn last (aliasing safety)
}

fn prop_strh_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[BH_OP_RT] as usize;
    let rn = ops[BH_OP_RN] as usize;
    let imm5 = ops[BH_OP_IMM5] as u32;
    let rn_base = pre.reg.r[rn];
    let addr = rn_base.wrapping_add(imm5 * 2);
    let expected = (pre.reg.r[rt] & 0xFFFF) as u16;
    let actual = post_bus.peek_u16(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new("STRH memory_half != Rt & 0xFFFF"))
    }
}

const STRH_IMM5_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "imm5",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_Rt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const STRH_IMM5_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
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

pub const STRH_IMM5_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory_half == Rt & 0xFFFF",
    check: prop_strh_mem_written,
}];

pub const STRH_IMM5: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH (Thumb-16, imm5)",
    encoding: Encoding {
        base: 0x0000_8000,
        width: 2,
        operand_fields: LDST_BH_IMM5_FIELDS,
    },
    operands: STRH_IMM5_OPERANDS,
    setup: setup_strh_imm5,
    execute: execute_thumb16,
    properties: STRH_IMM5_PROPERTIES,
};
