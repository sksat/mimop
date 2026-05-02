use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 25 — Thumb-16 Stack push (PUSH / PUSH_LR)
// ---------------------------------------------------------------------------
//
// PUSH / POP / LDM / STM all use an 8-bit `register_list` operand
// (bitmap of r0..r7). The shared helpers in this file are
// module-local; the framework's `PropertyCheck` enum stays focused on
// generic patterns. (Decision recorded after consulting nice-friend on
// 2026-05-02; alternatives A — 4 independent specs — and C — adding
// list-aware enum variants — were rejected.)
//
// ## Encoding
//
// | Mnemonic   | Base   | Always pushed | list domain        |
// |------------|--------|---------------|--------------------|
// | PUSH       | 0xB400 | r-list only   | list ∈ 1..=255     |
// | PUSH_LR    | 0xB500 | r-list + LR   | list ∈ 0..=255     |
//
// Splitting on the `M` bit (bit 8) is preferred over a single spec
// with `M` as an operand: it lets the operand domain express the
// `popcount(list) + M >= 1` UNPREDICTABLE constraint directly.
//
// ## Operation (ARMv6-M ARM A6.7.50)
//
// 1. `count = popcount(list) + M`
// 2. `SP_new = SP - 4 * count`
// 3. For each `i` ∈ {0..=7} with `list[i] = 1`, in ascending order,
//    write `r[i]` to `memory[SP_new + 4 * lower_count(list, i)]`.
// 4. If `M = 1`, write `LR` to `memory[SP_new + 4 * (count - 1)]`.
//
// ## SP placement
//
// `setup` overrides the active SP to `pc + 0x2000` (mid-window). With
// `count <= 9` this gives `SP_new ∈ [pc + 0x1FDC, pc + 0x2000]`, well
// inside the 16 KiB runner RAM window. Setup uses
// `state.reg.set_sp(...)` to stay SPSEL-agnostic; the property reads
// `pre.reg.sp()` and `post.reg.sp()` similarly.

// ===== Module-local helpers (shared by PUSH/POP/LDM/STM) =====

/// Iterate set-bit indices of an 8-bit bitmap in ascending order.
fn iter_register_list(list: u8) -> impl Iterator<Item = u8> {
    (0..8u8).filter(move |i| list & (1 << i) != 0)
}

/// Number of bits set below `target_reg` in `list`. This is the
/// stack/memory slot index (in 4-byte words) that `target_reg`
/// occupies in PUSH/POP/STM/LDM.
fn lower_count(list: u8, target_reg: u8) -> u32 {
    if target_reg >= 8 {
        return 0;
    }
    let mask = (1u8 << target_reg).wrapping_sub(1);
    (list & mask).count_ones()
}

/// Derive a deterministic 32-bit seed value for register `r` from a
/// caller-supplied `salt`. Each register gets a distinct value so a
/// PUSH/STM bug that swapped two registers' stored words would be
/// caught by the bus property. The mixing avoids zero salts producing
/// indistinguishable per-register values.
fn derive_reg_value(salt: u32, r: u8) -> u32 {
    salt.wrapping_add((r as u32) << 24)
        .wrapping_add(0xC0DE_0000)
}

/// Seed `r0..=r7` from `salt` so each register holds a value
/// distinguishable both by register index and by the salt. Used by
/// PUSH/STM setup to pre-fill registers before the instruction
/// captures them.
fn seed_low_regs_from_salt(state: &mut CpuState, salt: u32) {
    for r in 0u8..8 {
        state.reg.r[r as usize] = derive_reg_value(salt, r);
    }
}

/// Anchor the active stack pointer at `pc + STACK_SETUP_OFFSET`. This
/// is the canonical "mid-window" placement used by every multi-reg
/// spec so that the post-execute SP and any pushed bytes stay safely
/// inside the runner's 16 KiB RAM window even at the upper bound of
/// `count = 9` (8 GPRs + LR/PC).
const STACK_SETUP_OFFSET: u32 = 0x2000;

fn anchor_sp(state: &mut CpuState) {
    let new_sp = state.reg.pc.wrapping_add(STACK_SETUP_OFFSET);
    state.reg.set_sp(new_sp);
}

// ===== PUSH / PUSH_LR encoding fields =====

/// Encoded operand for PUSH and PUSH_LR: 8-bit register list.
const PUSH_FIELDS: &[OperandField] = &[OperandField {
    name: "register_list",
    bits: &[BitRange { lsb: 0, width: 8 }],
}];

const PUSH_OP_LIST: usize = 0;
const PUSH_OP_SEED: usize = 1;

/// PUSH: list ∈ 1..=255 (BitCount(registers) + M >= 1, with M = 0).
const PUSH_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "register_list",
        kind: OperandKind::Immediate { min: 1, max: 255 },
    },
    OperandDef {
        name: "seed_salt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

/// PUSH_LR: list ∈ 0..=255 (M = 1 always satisfies popcount constraint).
const PUSH_LR_OP_INIT_LR: usize = 2;

const PUSH_LR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "register_list",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "seed_salt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_LR",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_push(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let salt = ops[PUSH_OP_SEED] as u32;
    seed_low_regs_from_salt(state, salt);
    anchor_sp(state);
}

fn setup_push_lr(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let salt = ops[PUSH_OP_SEED] as u32;
    let init_lr = ops[PUSH_LR_OP_INIT_LR] as u32;
    seed_low_regs_from_salt(state, salt);
    state.reg.lr = init_lr;
    anchor_sp(state);
}

// ===== Common state-side properties =====

fn prop_push_sp_decrement(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
    extra_count: u32,
) -> Result<(), PropFailure> {
    let list = ops[PUSH_OP_LIST] as u8;
    let count = list.count_ones() + extra_count;
    let expected = pre.reg.sp().wrapping_sub(4 * count);
    if post.reg.sp() == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "PUSH SP != pre.SP - 4 * (popcount(list) + M)",
        ))
    }
}

fn prop_push_no_lr_sp(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    prop_push_sp_decrement(pre, post, ops, 0)
}

fn prop_push_lr_sp(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    prop_push_sp_decrement(pre, post, ops, 1)
}

fn prop_low_regs_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.r != post.reg.r {
        Err(PropFailure::new("PUSH must not modify any GPR"))
    } else {
        Ok(())
    }
}

fn prop_lr_unchanged(pre: &CpuState, post: &CpuState, _ops: &[u64]) -> Result<(), PropFailure> {
    if pre.reg.lr == post.reg.lr {
        Ok(())
    } else {
        Err(PropFailure::new("PUSH must not modify LR"))
    }
}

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
                "PUSH must not change inactive SP_process when MSP is active",
            ));
        }
    } else if pre.reg.sp_main != post.reg.sp_main {
        return Err(PropFailure::new(
            "PUSH must not change inactive SP_main when PSP is active",
        ));
    }
    Ok(())
}

// ===== Bus-side properties =====

/// For each register in `list`, verify its pre-state value was stored
/// at the correct stack offset. Optionally also check LR at the top
/// slot when `extra_lr_at_top` is true.
fn check_pushed_words(
    pre: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
    extra_lr_at_top: bool,
) -> Result<(), PropFailure> {
    let list = ops[PUSH_OP_LIST] as u8;
    let count = list.count_ones() + (extra_lr_at_top as u32);
    let sp_new = pre.reg.sp().wrapping_sub(4 * count);
    for i in iter_register_list(list) {
        let slot = lower_count(list, i);
        let addr = sp_new.wrapping_add(4 * slot);
        let actual = post_bus.peek_u32(addr);
        let expected = pre.reg.r[i as usize];
        if actual != expected {
            return Err(PropFailure::new(
                "PUSH stored word != pre.r[i] at expected stack slot",
            ));
        }
    }
    if extra_lr_at_top {
        let addr = sp_new.wrapping_add(4 * (count - 1));
        let actual = post_bus.peek_u32(addr);
        if actual != pre.reg.lr {
            return Err(PropFailure::new(
                "PUSH_LR stored LR slot != pre.lr at top of stack",
            ));
        }
    }
    Ok(())
}

fn prop_push_bus(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_pushed_words(pre, post_bus, ops, false)
}

fn prop_push_lr_bus(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    check_pushed_words(pre, post_bus, ops, true)
}

// ===== Spec definitions =====

const PUSH_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "SP -= 4 * popcount(list)",
        check: PropertyCheck::Custom(prop_push_no_lr_sp),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_low_regs_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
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

pub const PUSH_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[SP_new + 4 * lower_count(list, i)] == pre.r[i]",
    check: prop_push_bus,
}];

pub const PUSH: InstructionSpec<CpuState> = InstructionSpec {
    name: "PUSH (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_B400,
        width: 2,
        operand_fields: PUSH_FIELDS,
    },
    operands: PUSH_OPERANDS,
    setup: setup_push,
    execute: execute_thumb16,
    properties: PUSH_PROPERTIES,
};

const PUSH_LR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "SP -= 4 * (popcount(list) + 1)",
        check: PropertyCheck::Custom(prop_push_lr_sp),
    },
    Property {
        name: "all GPRs unchanged",
        check: PropertyCheck::Custom(prop_low_regs_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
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

pub const PUSH_LR_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "stack contents == pre.r[list bits] + pre.lr at top",
    check: prop_push_lr_bus,
}];

pub const PUSH_LR: InstructionSpec<CpuState> = InstructionSpec {
    name: "PUSH (Thumb-16, with LR)",
    encoding: Encoding {
        base: 0x0000_B500,
        width: 2,
        operand_fields: PUSH_FIELDS,
    },
    operands: PUSH_LR_OPERANDS,
    setup: setup_push_lr,
    execute: execute_thumb16,
    properties: PUSH_LR_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 26 — Thumb-16 Stack pop (POP / POP_PC)
// ---------------------------------------------------------------------------
//
// POP encoding: `1011 110 P reg_list[7:0]`. Two specs by `P` bit:
//
// | Mnemonic | Base   | list domain | Also popped | PC writes? |
// |----------|--------|-------------|-------------|------------|
// | POP      | 0xBC00 | 1..=255     | r-list only | no (PC+=2) |
// | POP_PC   | 0xBD00 | 0..=255     | r-list + PC | yes        |
//
// ## Operation
//
// 1. For each `i` ∈ {0..=7} with `list[i] = 1`, in ascending order,
//    `r[i] = memory[SP_pre + 4 * lower_count(list, i)]`.
// 2. If `P = 1`, `PC = memory[SP_pre + 4 * (count - 1)] & !1`
//    (interworking — Thumb bit cleared; branch behaviour).
// 3. `SP_new = SP_pre + 4 * count` where `count = popcount(list) + P`.
//
// ## Stack word seeding
//
// Setup pre-fills 9 stack slots (max needed for 8 regs + PC) with
// values derived from `seed_salt`. The top slot for POP_PC must
// never be in the EXC_RETURN range (`0xFFFFFFF0..=0xFFFFFFFF`)
// because the executor's BX-style return path treats those as
// exception-return sentinels. The salt is bounded to ensure
// `derive_stack_word` stays well below that range, and we OR with 1
// so POP_PC's loaded address has the Thumb bit set (the executor
// then strips bit 0 — the property mirrors that).

const POP_OP_LIST: usize = 0;
const POP_OP_SEED: usize = 1;

const POP_FIELDS: &[OperandField] = &[OperandField {
    name: "register_list",
    bits: &[BitRange { lsb: 0, width: 8 }],
}];

const POP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "register_list",
        kind: OperandKind::Immediate { min: 1, max: 255 },
    },
    OperandDef {
        name: "seed_salt",
        // Bounded so `derive_stack_word(salt, slot)` for slot up to 8
        // never reaches the EXC_RETURN range when used by POP_PC.
        kind: OperandKind::Immediate {
            min: 0,
            max: 0x3FFF_FFFE,
        },
    },
];

const POP_PC_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "register_list",
        kind: OperandKind::Immediate { min: 0, max: 255 },
    },
    OperandDef {
        name: "seed_salt",
        kind: OperandKind::Immediate {
            min: 0,
            max: 0x3FFF_FFFE,
        },
    },
];

/// Pre-filled stack word for slot index. The result is OR-ed with 1 to
/// keep POP_PC's loaded address Thumb-flagged (the executor strips
/// bit 0 — the property does the same when computing the expected PC).
fn derive_stack_word(salt: u32, slot: u32) -> u32 {
    salt.wrapping_add(slot.wrapping_mul(0x0001_0000))
        .wrapping_add(0x0BAD_0001)
        | 1
}

const POP_MAX_SLOTS: u32 = 9;

fn fill_stack_for_pop(bus: &mut MockBus, sp: u32, salt: u32) {
    for slot in 0..POP_MAX_SLOTS {
        let addr = sp.wrapping_add(slot * 4);
        let value = derive_stack_word(salt, slot);
        bus.write32(&(), addr, value)
            .expect("setup_pop: MockBus write32 inside the RAM window must succeed");
    }
}

fn setup_pop(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let salt = ops[POP_OP_SEED] as u32;
    anchor_sp(state);
    fill_stack_for_pop(bus, state.reg.sp(), salt);
}

fn prop_pop_loaded_regs(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let list = ops[POP_OP_LIST] as u8;
    let salt = ops[POP_OP_SEED] as u32;
    for i in iter_register_list(list) {
        let slot = lower_count(list, i);
        let expected = derive_stack_word(salt, slot);
        if post.reg.r[i as usize] != expected {
            return Err(PropFailure::new(
                "POP r[i] != memory[SP_pre + 4 * lower_count(list, i)]",
            ));
        }
    }
    let _ = pre; // pre-state not needed; expected derived from operand seed
    Ok(())
}

fn prop_pop_sp_increment(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
    extra_count: u32,
) -> Result<(), PropFailure> {
    let list = ops[POP_OP_LIST] as u8;
    let count = list.count_ones() + extra_count;
    let expected = pre.reg.sp().wrapping_add(4 * count);
    if post.reg.sp() == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "POP SP != pre.SP + 4 * (popcount(list) + P)",
        ))
    }
}

fn prop_pop_no_pc_sp(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    prop_pop_sp_increment(pre, post, ops, 0)
}

fn prop_pop_pc_sp(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    prop_pop_sp_increment(pre, post, ops, 1)
}

/// Registers *not* in the list must be unchanged.
fn prop_pop_non_list_regs_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let list = ops[POP_OP_LIST] as u8;
    for i in 0u8..8 {
        if list & (1 << i) == 0 && pre.reg.r[i as usize] != post.reg.r[i as usize] {
            return Err(PropFailure::new("POP modified a register not in the list"));
        }
    }
    Ok(())
}

const POP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "loaded registers match memory[SP_pre + slot]",
        check: PropertyCheck::Custom(prop_pop_loaded_regs),
    },
    Property {
        name: "registers not in list unchanged",
        check: PropertyCheck::Custom(prop_pop_non_list_regs_unchanged),
    },
    Property {
        name: "SP += 4 * popcount(list)",
        check: PropertyCheck::Custom(prop_pop_no_pc_sp),
    },
    Property {
        name: "inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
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

pub const POP: InstructionSpec<CpuState> = InstructionSpec {
    name: "POP (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_BC00,
        width: 2,
        operand_fields: POP_FIELDS,
    },
    operands: POP_OPERANDS,
    setup: setup_pop,
    execute: execute_thumb16,
    properties: POP_PROPERTIES,
};

// ===== POP_PC =====

fn prop_pop_pc_target(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let list = ops[POP_OP_LIST] as u8;
    let salt = ops[POP_OP_SEED] as u32;
    let count = list.count_ones() + 1;
    let pc_slot = count - 1;
    let stacked_pc = derive_stack_word(salt, pc_slot);
    let expected = stacked_pc & !1;
    if post.reg.pc == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "POP_PC PC != memory[SP_pre + 4 * (count - 1)] & !1",
        ))
    }
}

const POP_PC_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "loaded registers match memory[SP_pre + slot]",
        check: PropertyCheck::Custom(prop_pop_loaded_regs),
    },
    Property {
        name: "PC == memory[SP_pre + 4 * (count - 1)] & !1",
        check: PropertyCheck::Custom(prop_pop_pc_target),
    },
    Property {
        name: "registers not in list unchanged",
        check: PropertyCheck::Custom(prop_pop_non_list_regs_unchanged),
    },
    Property {
        name: "SP += 4 * (popcount(list) + 1)",
        check: PropertyCheck::Custom(prop_pop_pc_sp),
    },
    Property {
        name: "inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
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
];

pub const POP_PC: InstructionSpec<CpuState> = InstructionSpec {
    name: "POP (Thumb-16, with PC)",
    encoding: Encoding {
        base: 0x0000_BD00,
        width: 2,
        operand_fields: POP_FIELDS,
    },
    operands: POP_PC_OPERANDS,
    setup: setup_pop,
    execute: execute_thumb16,
    properties: POP_PC_PROPERTIES,
};

// ---------------------------------------------------------------------------
// Phase S-2 Step 27 — Thumb-16 LDM / STM (load/store multiple)
// ---------------------------------------------------------------------------
//
// | Mnemonic       | Base   | Direction | Writeback                |
// |----------------|--------|-----------|--------------------------|
// | LDM Rn!, list  | 0xC800 | bus -> r  | suppressed if Rn ∈ list  |
// | STM Rn!, list  | 0xC000 | r -> bus  | always                   |
//
// Encoding: `1100 op Rn[2:0] register_list[7:0]` (op=0 STM, op=1 LDM).
// `list ∈ 1..=255` (BitCount(list) >= 1; empty list is UNPREDICTABLE).
//
// ## LDM details
//
// - For each `i` ∈ list: `r[i] = memory[Rn + 4 * lower_count(list, i)]`.
// - If `Rn ∉ list`: `Rn += 4 * popcount(list)` (writeback).
// - If `Rn ∈ list`: writeback is suppressed; `r[Rn]` ends up with the
//   loaded word for slot `lower_count(list, Rn)`.
//
// ## STM details
//
// - Each register (in ascending order) is read at iteration time and
//   written to `memory[Rn + 4 * lower_count(list, i)]`.
// - When `Rn ∈ list`, ARMv6-M declares the stored value of Rn's slot
//   UNPREDICTABLE in general; the RP2040 implementation reads the
//   *original* `r[Rn]` (= base address) for every iteration since
//   writeback only happens after the loop. The spec captures this
//   deterministic behavior — see ARMv6-M ARM A6.7.40 NOTE.
// - Writeback is always applied: `Rn = base + 4 * popcount(list)`.

const LDST_M_OP_RN: usize = 0;
const LDST_M_OP_LIST: usize = 1;
const LDST_M_OP_SEED: usize = 2;

const LDST_M_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 8, width: 3 }],
    },
    OperandField {
        name: "register_list",
        bits: &[BitRange { lsb: 0, width: 8 }],
    },
];

const LDST_M_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "register_list",
        kind: OperandKind::Immediate { min: 1, max: 255 },
    },
    OperandDef {
        name: "seed_salt",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

const LDM_BASE_OFFSET: u32 = 0x2000;

// ===== LDM =====

fn setup_ldm(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[LDST_M_OP_RN] as usize;
    let salt = ops[LDST_M_OP_SEED] as u32;
    let base = state.reg.pc.wrapping_add(LDM_BASE_OFFSET);
    state.reg.r[rn] = base;
    // Pre-fill 8 slots (max needed). Loaded values feed registers,
    // including possibly Rn itself when Rn ∈ list — any u32 is valid.
    for slot in 0..8u32 {
        let addr = base.wrapping_add(slot * 4);
        let value = derive_stack_word(salt, slot);
        bus.write32(&(), addr, value)
            .expect("setup_ldm: MockBus write32 inside the RAM window must succeed");
    }
}

fn prop_ldm_loaded_regs(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let _ = pre;
    let list = ops[LDST_M_OP_LIST] as u8;
    let salt = ops[LDST_M_OP_SEED] as u32;
    for i in iter_register_list(list) {
        let slot = lower_count(list, i);
        let expected = derive_stack_word(salt, slot);
        if post.reg.r[i as usize] != expected {
            return Err(PropFailure::new(
                "LDM r[i] != memory[Rn + 4 * lower_count(list, i)]",
            ));
        }
    }
    Ok(())
}

fn prop_ldm_rn_writeback(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[LDST_M_OP_RN] as usize;
    let list = ops[LDST_M_OP_LIST] as u8;
    let salt = ops[LDST_M_OP_SEED] as u32;
    if list & (1u8 << rn) != 0 {
        // Rn ∈ list: writeback suppressed; loaded value supersedes.
        let slot = lower_count(list, rn as u8);
        let expected = derive_stack_word(salt, slot);
        if post.reg.r[rn] != expected {
            return Err(PropFailure::new(
                "LDM Rn ∈ list: post.r[Rn] != loaded word at Rn's slot",
            ));
        }
    } else {
        let count = list.count_ones();
        let expected = pre.reg.r[rn].wrapping_add(4 * count);
        if post.reg.r[rn] != expected {
            return Err(PropFailure::new(
                "LDM Rn ∉ list: post.r[Rn] != pre.r[Rn] + 4 * popcount(list)",
            ));
        }
    }
    Ok(())
}

/// Registers not in the list and not Rn must be unchanged.
fn prop_ldm_other_regs_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[LDST_M_OP_RN] as usize;
    let list = ops[LDST_M_OP_LIST] as u8;
    for i in 0u8..8 {
        if i as usize == rn {
            continue;
        }
        if list & (1 << i) == 0 && pre.reg.r[i as usize] != post.reg.r[i as usize] {
            return Err(PropFailure::new(
                "LDM modified a register not in list and not Rn",
            ));
        }
    }
    Ok(())
}

const LDM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "loaded registers match memory[Rn + slot]",
        check: PropertyCheck::Custom(prop_ldm_loaded_regs),
    },
    Property {
        name: "Rn writeback (suppressed if Rn ∈ list)",
        check: PropertyCheck::Custom(prop_ldm_rn_writeback),
    },
    Property {
        name: "registers not in list and not Rn unchanged",
        check: PropertyCheck::Custom(prop_ldm_other_regs_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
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

pub const LDM: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDM Rn!, list (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_C800,
        width: 2,
        operand_fields: LDST_M_FIELDS,
    },
    operands: LDST_M_OPERANDS,
    setup: setup_ldm,
    execute: execute_thumb16,
    properties: LDM_PROPERTIES,
};

// ===== STM =====
//
// `Rn` is seeded *after* `r0..r7` so that the base-address seed always
// wins, and the property reads `pre.r[rn]` (= base) for the expected
// stored value when Rn ∈ list. Setup also pre-fills memory at the
// stack slots with sentinel patterns so a "STM didn't write at all"
// regression would be caught (the slot would still hold the sentinel).

const STM_PRE_FILL_PATTERN: u32 = 0xDEAD_BEEF;

fn setup_stm(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[LDST_M_OP_RN] as usize;
    let salt = ops[LDST_M_OP_SEED] as u32;
    seed_low_regs_from_salt(state, salt);
    let base = state.reg.pc.wrapping_add(LDM_BASE_OFFSET);
    state.reg.r[rn] = base;
    for slot in 0..8u32 {
        let addr = base.wrapping_add(slot * 4);
        bus.write32(&(), addr, STM_PRE_FILL_PATTERN)
            .expect("setup_stm: MockBus write32 inside the RAM window must succeed");
    }
}

fn prop_stm_bus(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[LDST_M_OP_RN] as usize;
    let list = ops[LDST_M_OP_LIST] as u8;
    let base = pre.reg.r[rn];
    for i in iter_register_list(list) {
        let slot = lower_count(list, i);
        let addr = base.wrapping_add(4 * slot);
        let stored = post_bus.peek_u32(addr);
        let expected = pre.reg.r[i as usize];
        if stored != expected {
            return Err(PropFailure::new(
                "STM stored word at Rn + 4 * slot != pre.r[i] (RP2040 reads each register at iteration time)",
            ));
        }
    }
    Ok(())
}

fn prop_stm_rn_writeback(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[LDST_M_OP_RN] as usize;
    let list = ops[LDST_M_OP_LIST] as u8;
    let count = list.count_ones();
    let expected = pre.reg.r[rn].wrapping_add(4 * count);
    if post.reg.r[rn] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STM post.r[Rn] != pre.r[Rn] + 4 * popcount(list) (writeback)",
        ))
    }
}

/// All registers other than Rn must be unchanged.
fn prop_stm_other_regs_unchanged(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[LDST_M_OP_RN] as usize;
    for i in 0u8..8 {
        if i as usize == rn {
            continue;
        }
        if pre.reg.r[i as usize] != post.reg.r[i as usize] {
            return Err(PropFailure::new("STM modified a register other than Rn"));
        }
    }
    Ok(())
}

const STM_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rn writeback: post.r[Rn] = pre.r[Rn] + 4 * popcount(list)",
        check: PropertyCheck::Custom(prop_stm_rn_writeback),
    },
    Property {
        name: "registers other than Rn unchanged",
        check: PropertyCheck::Custom(prop_stm_other_regs_unchanged),
    },
    Property {
        name: "LR unchanged",
        check: PropertyCheck::Custom(prop_lr_unchanged),
    },
    Property {
        name: "inactive SP bank unchanged",
        check: PropertyCheck::Custom(prop_inactive_sp_unchanged),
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

pub const STM_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + 4 * lower_count(list, i)] == pre.r[i] for each i ∈ list",
    check: prop_stm_bus,
}];

pub const STM: InstructionSpec<CpuState> = InstructionSpec {
    name: "STM Rn!, list (Thumb-16)",
    encoding: Encoding {
        base: 0x0000_C000,
        width: 2,
        operand_fields: LDST_M_FIELDS,
    },
    operands: LDST_M_OPERANDS,
    setup: setup_stm,
    execute: execute_thumb16,
    properties: STM_PROPERTIES,
};
