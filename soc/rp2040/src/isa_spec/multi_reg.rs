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
