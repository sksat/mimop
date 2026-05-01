use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 18 — Thumb-16 Extend / Reverse
// ---------------------------------------------------------------------------
//
// Seven encoding-similar specs in the misc-16 group `1011 ext_op[5:0]
// Rm[2:0] Rd[2:0]`:
//
// | Mnemonic | Base   | Operation                                 |
// |----------|--------|-------------------------------------------|
// | SXTH     | 0xB200 | Rd = sign_extend(Rm[15:0])                |
// | SXTB     | 0xB240 | Rd = sign_extend(Rm[7:0])                 |
// | UXTH     | 0xB280 | Rd = Rm & 0xFFFF                          |
// | UXTB     | 0xB2C0 | Rd = Rm & 0xFF                            |
// | REV      | 0xBA00 | Rd = byte_swap(Rm)                        |
// | REV16    | 0xBA40 | Rd = swap each halfword's bytes           |
// | REVSH    | 0xBAC0 | Rd = sign_extend(byte_swap(Rm[15:0]) i16) |
//
// All seven share:
// - 2 encoded operands `[Rd, Rm]` + 1 env operand `[init_Rm]` (value
//   seeded into r[Rm] before execute)
// - Identical encoding field layout (Rd[2:0], Rm[5:3])
// - No flags touched, PC += 2
// - Rm unchanged unless Rd == Rm (the destination write would clobber
//   the source register; ARM permits this — the read happens before
//   the write semantically)

const EXT_OP_RD: usize = 0;
const EXT_OP_RM: usize = 1;
const EXT_OP_INIT_RM: usize = 2;

const EXT_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
];

const EXT_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_ext(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rm = ops[EXT_OP_RM] as usize;
    state.reg.r[rm] = ops[EXT_OP_INIT_RM] as u32;
}

/// Rm must be unchanged unless Rd aliases Rm (in which case the
/// destination write clobbers the shared register with the result).
fn prop_ext_rm_unchanged_unless_aliased(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[EXT_OP_RD] as usize;
    let rm = ops[EXT_OP_RM] as usize;
    if rd == rm {
        return Ok(());
    }
    if post.reg.r[rm] == pre.reg.r[rm] {
        Ok(())
    } else {
        Err(PropFailure::new(
            "Rm must not change (extend/reverse, Rd != Rm)",
        ))
    }
}

// === Per-operation result functions ===

fn prop_sxth_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[EXT_OP_RD] as usize;
    let init_rm = ops[EXT_OP_INIT_RM] as u32;
    let expected = init_rm as i16 as i32 as u32;
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SXTH Rd != sign_extend(Rm[15:0])"))
    }
}

fn prop_sxtb_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[EXT_OP_RD] as usize;
    let init_rm = ops[EXT_OP_INIT_RM] as u32;
    let expected = init_rm as i8 as i32 as u32;
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SXTB Rd != sign_extend(Rm[7:0])"))
    }
}

fn prop_uxth_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[EXT_OP_RD] as usize;
    let init_rm = ops[EXT_OP_INIT_RM] as u32;
    let expected = init_rm & 0xFFFF;
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("UXTH Rd != Rm & 0xFFFF"))
    }
}

fn prop_uxtb_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[EXT_OP_RD] as usize;
    let init_rm = ops[EXT_OP_INIT_RM] as u32;
    let expected = init_rm & 0xFF;
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("UXTB Rd != Rm & 0xFF"))
    }
}

fn prop_rev_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[EXT_OP_RD] as usize;
    let init_rm = ops[EXT_OP_INIT_RM] as u32;
    let expected = init_rm.swap_bytes();
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("REV Rd != byte_swap(Rm)"))
    }
}

fn prop_rev16_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[EXT_OP_RD] as usize;
    let init_rm = ops[EXT_OP_INIT_RM] as u32;
    // Swap each halfword's bytes: ABCD -> BADC.
    let expected = ((init_rm & 0xFF00FF00) >> 8) | ((init_rm & 0x00FF00FF) << 8);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("REV16 Rd != per-halfword byte swap"))
    }
}

fn prop_revsh_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[EXT_OP_RD] as usize;
    let init_rm = ops[EXT_OP_INIT_RM] as u32;
    // Reverse the low halfword's bytes, then sign-extend the result as i16.
    let lo = (init_rm & 0xFF) as u8;
    let hi = ((init_rm >> 8) & 0xFF) as u8;
    let half = ((lo as u16) << 8) | (hi as u16);
    let expected = half as i16 as i32 as u32;
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "REVSH Rd != sign_extend(byte_swap_lo_half)",
        ))
    }
}

/// Build the 7 properties shared by every extend/reverse spec. Differs
/// only by the result-check fn pointer.
macro_rules! ext_properties {
    ($result_check:ident, $result_name:expr) => {
        &[
            Property {
                name: $result_name,
                check: PropertyCheck::Custom($result_check),
            },
            Property {
                name: "Rm unchanged (unless Rd == Rm)",
                check: PropertyCheck::Custom(prop_ext_rm_unchanged_unless_aliased),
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

const SXTH_PROPERTIES: &[Property<CpuState>] =
    ext_properties!(prop_sxth_result, "Rd == sign_extend(Rm[15:0])");
const SXTB_PROPERTIES: &[Property<CpuState>] =
    ext_properties!(prop_sxtb_result, "Rd == sign_extend(Rm[7:0])");
const UXTH_PROPERTIES: &[Property<CpuState>] =
    ext_properties!(prop_uxth_result, "Rd == Rm & 0xFFFF");
const UXTB_PROPERTIES: &[Property<CpuState>] = ext_properties!(prop_uxtb_result, "Rd == Rm & 0xFF");
const REV_PROPERTIES: &[Property<CpuState>] =
    ext_properties!(prop_rev_result, "Rd == byte_swap(Rm)");
const REV16_PROPERTIES: &[Property<CpuState>] =
    ext_properties!(prop_rev16_result, "Rd == per-halfword byte swap(Rm)");
const REVSH_PROPERTIES: &[Property<CpuState>] = ext_properties!(
    prop_revsh_result,
    "Rd == sign_extend(byte_swap(Rm[15:0]) as i16)"
);

/// Build a spec const with shared encoding fields and operand list.
macro_rules! ext_spec {
    ($name:expr, $base:expr, $properties:ident) => {
        InstructionSpec {
            name: $name,
            encoding: Encoding {
                base: $base,
                width: 2,
                operand_fields: EXT_FIELDS,
            },
            operands: EXT_OPERANDS,
            setup: setup_ext,
            execute: execute_thumb16,
            properties: $properties,
        }
    };
}

pub const SXTH: InstructionSpec<CpuState> = ext_spec!("SXTH", 0x0000_B200, SXTH_PROPERTIES);
pub const SXTB: InstructionSpec<CpuState> = ext_spec!("SXTB", 0x0000_B240, SXTB_PROPERTIES);
pub const UXTH: InstructionSpec<CpuState> = ext_spec!("UXTH", 0x0000_B280, UXTH_PROPERTIES);
pub const UXTB: InstructionSpec<CpuState> = ext_spec!("UXTB", 0x0000_B2C0, UXTB_PROPERTIES);
pub const REV: InstructionSpec<CpuState> = ext_spec!("REV", 0x0000_BA00, REV_PROPERTIES);
pub const REV16: InstructionSpec<CpuState> = ext_spec!("REV16", 0x0000_BA40, REV16_PROPERTIES);
pub const REVSH: InstructionSpec<CpuState> = ext_spec!("REVSH", 0x0000_BAC0, REVSH_PROPERTIES);
