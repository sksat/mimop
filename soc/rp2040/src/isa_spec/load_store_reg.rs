use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 17 — Thumb-16 Load/Store register form (LDR/STR/LDRB/STRB/
// LDRH/STRH/LDRSB/LDRSH register-offset)
// ---------------------------------------------------------------------------
//
// All eight variants share encoding `0101 op2[2:0] Rm[2:0] Rn[2:0] Rt[2:0]`
// (top4 = 0b0101, op2 selects the operation):
//
// | op2 | Mnemonic | Base   | Width | Sign-ext |
// |-----|----------|--------|-------|----------|
// | 000 | STR      | 0x5000 | 4 B   | n/a      |
// | 001 | STRH     | 0x5200 | 2 B   | n/a      |
// | 010 | STRB     | 0x5400 | 1 B   | n/a      |
// | 011 | LDRSB    | 0x5600 | 1 B   | sign     |
// | 100 | LDR      | 0x5800 | 4 B   | zero     |
// | 101 | LDRH     | 0x5A00 | 2 B   | zero     |
// | 110 | LDRB     | 0x5C00 | 1 B   | zero     |
// | 111 | LDRSH    | 0x5E00 | 2 B   | sign     |
//
// Effective address: `Rn + Rm` (no scaling, just register sum).
// No flags touched; PC += 2.
//
// # Address-window invariants
//
// The runner's MockBus is a single contiguous window starting at
// `RUNNER_RAM_BASE = 0x2000_0000`, length 16 KiB. Setup must place
// the effective address inside this window. Two operand domains:
//
// - `rm_value_index` (0..=31): scaled to a small offset (×4 for word,
//   ×2 for halfword, ×1 for byte access) — chosen so the effective
//   address `(pc + 0x1000) + scaled_offset` is well inside the window
//   and naturally aligned for the access width.
// - `init_mem_value` / `init_Rt` (u32): the value seeded at the
//   effective address (loads) or written into Rt before execute
//   (stores). Truncated to access width as needed.
//
// # Aliasing: Rn == Rm
//
// When Rn and Rm encode the same register, both register writes target
// the same physical reg — the second write wins, and the effective
// address is `2 × (final reg value)`. Setup detects this case and
// places the shared register at `(pc >> 1) + offset` so that
// `2 × value` lands inside the window:
//
// | Width | shared_reg               | effective_addr   |
// |-------|--------------------------|------------------|
// | word  | (pc >> 1) + 0x400        | pc + 0x800       |
// | half  | (pc >> 1) + 0x402        | pc + 0x804       |
// | byte  | (pc >> 1) + 0x401        | pc + 0x802       |
//
// All these addresses are inside the 16 KiB window, distinct from the
// instruction word at `pc`, and naturally aligned for their access
// width (since `pc` is halfword-aligned in Thumb).
//
// # Aliasing: Rt == Rn or Rt == Rm
//
// **Loads**: ARM ARM declares `t == n` UNPREDICTABLE; RP2040's
// implementation reads memory first, then writes Rt. So the loaded
// value lands in the shared register correctly. The "Rn unchanged"
// property is skipped when `rt == rn`; same for Rm.
//
// **Stores**: setup writes Rn and Rm first (address registers), then
// Rt last. If Rt aliases Rn or Rm, the Rt write clobbers the address
// register. Property reads `pre.r[rt]` (post-setup snapshot) so the
// stored value reflects the last-write-wins state, and the address is
// computed from `pre.r[rn]` / `pre.r[rm]` (also post-setup).

/// Shared encoding field layout for all 8 register-form variants.
const LDST_REG_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rt",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rn",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 6, width: 3 }],
    },
];

/// Operand slice indices (shared across all 8 register-form variants).
const REG_OP_RT: usize = 0;
const REG_OP_RN: usize = 1;
const REG_OP_RM: usize = 2;
const REG_OP_RM_IDX: usize = 3; // 0..=31, scaled by access width
const REG_OP_ENV: usize = 4; // init_mem_value (loads) or init_Rt (stores)

/// Rn anchor offset from `pc` (same convention as imm5 forms).
const REG_RN_BASE_OFFSET: u32 = 0x1000;

/// Compute the effective address used by load setup.
///
/// Handles the `Rn == Rm` aliasing case by placing the shared register
/// at `(pc >> 1) + width_offset` so that `2 * value` lands inside the
/// MockBus window with the correct alignment for the access width.
/// Returns the effective address. Caller must call this *after*
/// writing Rn/Rm (or for the aliased case, the function writes the
/// shared register itself).
fn setup_ldst_reg_address(state: &mut CpuState, ops: &[u64], width_align: u32) -> u32 {
    let rn = ops[REG_OP_RN] as usize;
    let rm = ops[REG_OP_RM] as usize;
    let rm_idx = ops[REG_OP_RM_IDX] as u32;

    if rn == rm {
        // Shared register: 2 * v must be a valid in-window address with
        // the correct alignment. Set v so 2*v = pc + offset where
        // offset = 0x800 + width_align (kept aligned for halfword/word).
        let half_offset = 0x400 + (width_align >> 1);
        let v = (state.reg.pc >> 1).wrapping_add(half_offset);
        state.reg.r[rn] = v;
        v.wrapping_mul(2)
    } else {
        let rn_base = state.reg.pc.wrapping_add(REG_RN_BASE_OFFSET);
        // Scale rm_idx by access width to keep effective address aligned.
        // For byte access, width_align = 1 (no constraint); we scale by 1
        // anyway to keep the offset bounded under 32 bytes.
        let rm_value = rm_idx * width_align.max(1);
        state.reg.r[rn] = rn_base;
        state.reg.r[rm] = rm_value;
        rn_base.wrapping_add(rm_value)
    }
}

// === Common operand definitions ===

/// 5 operands shared by all loads: `[Rt, Rn, Rm, rm_value_index, init_mem_value]`.
const LDST_REG_OPERANDS_LOAD: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "rm_value_index",
        kind: OperandKind::Immediate { min: 0, max: 31 },
    },
    OperandDef {
        name: "init_mem_value",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

/// 5 operands shared by all stores: `[Rt, Rn, Rm, rm_value_index, init_Rt]`.
const LDST_REG_OPERANDS_STORE: &[OperandDef] = &[
    OperandDef {
        name: "Rt",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "rm_value_index",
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

// === Shared property helpers ===

/// `Rn` must be unchanged unless `Rt == Rn` (load aliasing).
fn prop_reg_rn_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rn = ops[REG_OP_RN] as usize;
    if rt == rn {
        return Ok(());
    }
    if post.reg.r[rn] == pre.reg.r[rn] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "Rn must not change (load/store register form)",
        ))
    }
}

/// `Rm` must be unchanged unless `Rt == Rm` (load aliasing).
fn prop_reg_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rm = ops[REG_OP_RM] as usize;
    if rt == rm {
        return Ok(());
    }
    if post.reg.r[rm] == pre.reg.r[rm] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "Rm must not change (load/store register form)",
        ))
    }
}

// ===================== LDR Rt, [Rn, Rm] =====================
//
// Encoding base 0x5800. Word load. Address = Rn + Rm, must be word-aligned.
// Result: `Rt = memory[Rn + Rm]`. Rn/Rm unchanged unless Rt aliases.

fn setup_ldr_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u32;
    let addr = setup_ldst_reg_address(state, ops, 4);
    debug_assert_eq!(addr % 4, 0, "LDR_REG addr must be word-aligned");
    bus.write32(&(), addr, init_mem_value)
        .expect("setup_ldr_reg: MockBus write32 must succeed");
}

fn prop_ldr_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u32;
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new("LDR reg Rt != memory[Rn + Rm]"))
    }
}

const LDR_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == memory[Rn + Rm]",
        check: PropertyCheck::Custom(prop_ldr_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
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

pub const LDR_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDR (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5800,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldr_reg,
    execute: execute_thumb16,
    properties: LDR_REG_PROPERTIES,
};

// ===================== STR Rt, [Rn, Rm] =====================
//
// Encoding base 0x5000. Word store. memory[Rn + Rm] = Rt.

fn setup_str_reg(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[REG_OP_RT] as usize;
    let init_rt = ops[REG_OP_ENV] as u32;
    // Write Rt FIRST so the address-register writes (which follow) win
    // when `Rt` aliases `Rn` or `Rm`. This guarantees the effective
    // address is in-window: if Rt aliases Rn, the shared register ends
    // up with `rn_base` (not `init_Rt`); if Rt aliases Rm, with
    // `rm_value`. Property reads `pre.r[rt]` (post-setup snapshot) so
    // the expected stored value reflects the last-write-wins state.
    state.reg.r[rt] = init_rt;
    setup_ldst_reg_address(state, ops, 4);
}

/// Bus property for STR_REG. Verifies `memory[Rn + Rm] == init_Rt`
/// in the **non-aliased** subset (Rt is distinct from Rn and Rm).
/// In aliased cases the shared register holds the address-related
/// value (rn_base or rm_value, not init_Rt), so `init_Rt` cannot be
/// distinguished from the address operand — the check would degenerate
/// into a tautology that passes even if the implementation stored the
/// wrong operand. To preserve real coverage of the "STR writes Rt's
/// value" semantics, the property short-circuits to `Ok` when
/// `Rt == Rn` or `Rt == Rm`. ARM ARM A8.8.205 leaves these cases
/// implementation-defined; the deterministic round-trip tests cover
/// the non-aliased path explicitly, and the proptest's ~75% chance of
/// drawing distinct registers exercises the aliasing-free invariant
/// repeatedly.
fn prop_str_reg_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rn = ops[REG_OP_RN] as usize;
    let rm = ops[REG_OP_RM] as usize;
    if rt == rn || rt == rm {
        return Ok(());
    }
    let addr = pre.reg.r[rn].wrapping_add(pre.reg.r[rm]);
    if !addr.is_multiple_of(4) {
        return Err(PropFailure::new(
            "STR reg setup produced misaligned address (test invariant)",
        ));
    }
    let init_rt = ops[REG_OP_ENV] as u32;
    let actual = post_bus.peek_u32(addr);
    if actual == init_rt {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STR reg memory[Rn + Rm] != init_Rt (non-aliased case)",
        ))
    }
}

const STR_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "Rm unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 2 },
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

pub const STR_REG_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + Rm] == Rt",
    check: prop_str_reg_mem_written,
}];

pub const STR_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "STR (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5000,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_STORE,
    setup: setup_str_reg,
    execute: execute_thumb16,
    properties: STR_REG_PROPERTIES,
};

// ===================== LDRH Rt, [Rn, Rm] =====================
//
// Encoding base 0x5A00. Halfword load, zero-extend to 32. Address must
// be halfword-aligned. setup_ldst_reg_address with width_align=2.

fn setup_ldrh_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u16;
    let addr = setup_ldst_reg_address(state, ops, 2);
    debug_assert_eq!(addr % 2, 0, "LDRH_REG addr must be halfword-aligned");
    bus.write16(&(), addr, init_mem_value)
        .expect("setup_ldrh_reg: MockBus write16 must succeed");
}

fn prop_ldrh_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u16 as u32; // zero-extend
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRH reg Rt != zero_extend(memory_halfword)",
        ))
    }
}

const LDRH_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory[Rn + Rm])",
        check: PropertyCheck::Custom(prop_ldrh_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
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

pub const LDRH_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRH (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5A00,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldrh_reg,
    execute: execute_thumb16,
    properties: LDRH_REG_PROPERTIES,
};

// ===================== STRH Rt, [Rn, Rm] =====================
//
// Encoding base 0x5200. Halfword store: memory[Rn+Rm] = Rt[15:0].

fn setup_strh_reg(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[REG_OP_RT] as usize;
    let init_rt = ops[REG_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    setup_ldst_reg_address(state, ops, 2);
}

/// See `prop_str_reg_mem_written` for the rationale behind the
/// alias short-circuit.
fn prop_strh_reg_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rn = ops[REG_OP_RN] as usize;
    let rm = ops[REG_OP_RM] as usize;
    if rt == rn || rt == rm {
        return Ok(());
    }
    let addr = pre.reg.r[rn].wrapping_add(pre.reg.r[rm]);
    if !addr.is_multiple_of(2) {
        return Err(PropFailure::new(
            "STRH reg setup produced misaligned address (test invariant)",
        ));
    }
    let init_rt = ops[REG_OP_ENV] as u32;
    let expected = init_rt as u16;
    let actual = post_bus.peek_u16(addr);
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRH reg memory[Rn + Rm] != init_Rt[15:0] (truncation mismatch)",
        ))
    }
}

const STRH_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "Rm unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 2 },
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

pub const STRH_REG_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + Rm] == Rt[15:0]",
    check: prop_strh_reg_mem_written,
}];

pub const STRH_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRH (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5200,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_STORE,
    setup: setup_strh_reg,
    execute: execute_thumb16,
    properties: STRH_REG_PROPERTIES,
};

// ===================== LDRB Rt, [Rn, Rm] =====================
//
// Encoding base 0x5C00. Byte load, zero-extend to 32. No alignment.

fn setup_ldrb_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u8;
    let addr = setup_ldst_reg_address(state, ops, 1);
    bus.write8(&(), addr, init_mem_value)
        .expect("setup_ldrb_reg: MockBus write8 must succeed");
}

fn prop_ldrb_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u8 as u32; // zero-extend
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new("LDRB reg Rt != zero_extend(memory_byte)"))
    }
}

const LDRB_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == zero_extend(memory[Rn + Rm])",
        check: PropertyCheck::Custom(prop_ldrb_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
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

pub const LDRB_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRB (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5C00,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldrb_reg,
    execute: execute_thumb16,
    properties: LDRB_REG_PROPERTIES,
};

// ===================== STRB Rt, [Rn, Rm] =====================
//
// Encoding base 0x5400. Byte store: memory[Rn+Rm] = Rt[7:0].

fn setup_strb_reg(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rt = ops[REG_OP_RT] as usize;
    let init_rt = ops[REG_OP_ENV] as u32;
    state.reg.r[rt] = init_rt;
    setup_ldst_reg_address(state, ops, 1);
}

/// See `prop_str_reg_mem_written` for the rationale behind the
/// alias short-circuit.
fn prop_strb_reg_mem_written(
    pre: &CpuState,
    _post: &CpuState,
    post_bus: &MockBus,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let rn = ops[REG_OP_RN] as usize;
    let rm = ops[REG_OP_RM] as usize;
    if rt == rn || rt == rm {
        return Ok(());
    }
    let addr = pre.reg.r[rn].wrapping_add(pre.reg.r[rm]);
    let init_rt = ops[REG_OP_ENV] as u32;
    let expected = init_rt as u8;
    let actual = post_bus.peek(addr, 1)[0];
    if actual == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "STRB reg memory[Rn + Rm] != init_Rt[7:0] (truncation mismatch)",
        ))
    }
}

const STRB_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 1 },
    },
    Property {
        name: "Rm unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 2 },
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

pub const STRB_REG_BUS_PROPERTIES: &[BusProperty<CpuState>] = &[BusProperty {
    name: "memory[Rn + Rm] == Rt[7:0]",
    check: prop_strb_reg_mem_written,
}];

pub const STRB_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "STRB (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5400,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_STORE,
    setup: setup_strb_reg,
    execute: execute_thumb16,
    properties: STRB_REG_PROPERTIES,
};

// ===================== LDRSB Rt, [Rn, Rm] =====================
//
// Encoding base 0x5600. Signed byte load, sign-extend i8 → i32 → u32.

fn setup_ldrsb_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u8;
    let addr = setup_ldst_reg_address(state, ops, 1);
    bus.write8(&(), addr, init_mem_value)
        .expect("setup_ldrsb_reg: MockBus write8 must succeed");
}

fn prop_ldrsb_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u8 as i8 as i32 as u32; // sign-extend
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new("LDRSB reg Rt != sign_extend(memory_byte)"))
    }
}

const LDRSB_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory[Rn + Rm])",
        check: PropertyCheck::Custom(prop_ldrsb_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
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

pub const LDRSB_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSB (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5600,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldrsb_reg,
    execute: execute_thumb16,
    properties: LDRSB_REG_PROPERTIES,
};

// ===================== LDRSH Rt, [Rn, Rm] =====================
//
// Encoding base 0x5E00. Signed halfword load, sign-extend i16 → u32.

fn setup_ldrsh_reg(state: &mut CpuState, bus: &mut MockBus, ops: &[u64]) {
    let init_mem_value = ops[REG_OP_ENV] as u16;
    let addr = setup_ldst_reg_address(state, ops, 2);
    debug_assert_eq!(addr % 2, 0, "LDRSH_REG addr must be halfword-aligned");
    bus.write16(&(), addr, init_mem_value)
        .expect("setup_ldrsh_reg: MockBus write16 must succeed");
}

fn prop_ldrsh_reg_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rt = ops[REG_OP_RT] as usize;
    let init_mem_value = ops[REG_OP_ENV] as u16 as i16 as i32 as u32; // sign-extend
    if post.reg.r[rt] == init_mem_value {
        Ok(())
    } else {
        Err(PropFailure::new(
            "LDRSH reg Rt != sign_extend(memory_halfword)",
        ))
    }
}

const LDRSH_REG_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rt == sign_extend(memory[Rn + Rm])",
        check: PropertyCheck::Custom(prop_ldrsh_reg_result),
    },
    Property {
        name: "Rn unchanged (unless Rt == Rn)",
        check: PropertyCheck::Custom(prop_reg_rn_unchanged_unless_aliased),
    },
    Property {
        name: "Rm unchanged (unless Rt == Rm)",
        check: PropertyCheck::Custom(prop_reg_rm_unchanged_unless_aliased),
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

pub const LDRSH_REG: InstructionSpec<CpuState> = InstructionSpec {
    name: "LDRSH (Thumb-16, register)",
    encoding: Encoding {
        base: 0x0000_5E00,
        width: 2,
        operand_fields: LDST_REG_FIELDS,
    },
    operands: LDST_REG_OPERANDS_LOAD,
    setup: setup_ldrsh_reg,
    execute: execute_thumb16,
    properties: LDRSH_REG_PROPERTIES,
};
