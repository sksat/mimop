//! Thumb-32 system-register access specs.
//!
//! Phase S-2 Steps 87-92 (MRS/MSR PRIMASK, CONTROL, MSP, PSP, APSR) and
//! Steps 106-109 (MRS IPSR/EPSR/xPSR, MSR xPSR). Shared helpers live in
//! the parent module (`use super::*`).

use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 87 — MRS Rd, PRIMASK (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// M33-specific Thumb-32 read of a special register. The full MRS
// encoding selects the special register via the 8-bit `sysm` field,
// but each sysm value has different read semantics (APSR/EPSR/xPSR
// reconstruct from internal flag/IT state, MSP/PSP route via the SP
// banks, etc.). This spec focuses on `sysm = 16` (PRIMASK), the
// simplest non-trivial case: the read returns `state.primask as u32`
// (0 or 1).
//
// Encoding:
//   hw1 = 1111 0011 1110 1111  = 0xF3EF
//   hw2 = 1000 Rd sysm          (Rd at [11:8], sysm at [7:0])
//
// With sysm = 16 baked into the base, only Rd remains variable:
//   Base u32 = 0x8010_F3EF
//   Rd at u32 [27:24]
//
// Operation:
//   Rd = u32::from(state.primask)  (0 or 1)
// PRIMASK and other state unchanged. PC += 4. No flag updates.

const MRS_PRIMASK_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_PRIMASK_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_primask",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_mrs_primask(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.primask = ops[1] != 0;
}

fn prop_mrs_primask_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let expected = u32::from(pre.reg.primask);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MRS Rd != u32::from(pre.PRIMASK)"))
    }
}

fn prop_mrs_primask_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.primask == post.reg.primask {
        Ok(())
    } else {
        Err(PropFailure::new("MRS must not modify PRIMASK"))
    }
}

const MRS_PRIMASK_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.PRIMASK (0 or 1)",
        check: PropertyCheck::Custom(prop_mrs_primask_result),
    },
    Property {
        name: "PRIMASK unchanged",
        check: PropertyCheck::Custom(prop_mrs_primask_unchanged),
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

pub const MRS_PRIMASK: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, PRIMASK (Thumb-32)",
    encoding: Encoding {
        base: 0x8010_F3EF,
        width: 4,
        operand_fields: MRS_PRIMASK_FIELDS,
    },
    operands: MRS_PRIMASK_OPERANDS,
    setup: setup_mrs_primask,
    execute: execute_thumb16,
    properties: MRS_PRIMASK_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 88 — MSR PRIMASK, Rn (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Companion to MRS PRIMASK (Step 87): writes the low bit of Rn into
// state.primask. Other Rn bits are ignored per ARMv8-M ARM (PRIMASK is
// 1 bit wide).
//
// Encoding:
//   hw1 = 1111 0011 1000 Rn     = 0xF380 + Rn
//   hw2 = 1000 1000 sysm        = 0x8800 + sysm
//
// With sysm = 16 (PRIMASK) baked into base:
//   Base u32 = 0x8810_F380
//   Rn at u32 [3:0]
//
// Operation:
//   state.primask = (Rn & 1) != 0
// Rn unchanged. PC += 4. No flag updates.

const MSR_PRIMASK_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_PRIMASK_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_primask",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_msr_primask(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
    state.reg.primask = ops[2] != 0;
}

fn prop_msr_primask_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let expected = (pre.reg.r[rn] & 1) != 0;
    if post.reg.primask == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MSR PRIMASK != (pre.Rn & 1) != 0"))
    }
}

const MSR_PRIMASK_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "PRIMASK == (pre.Rn & 1) != 0",
        check: PropertyCheck::Custom(prop_msr_primask_result),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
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

pub const MSR_PRIMASK: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR PRIMASK, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8810_F380,
        width: 4,
        operand_fields: MSR_PRIMASK_FIELDS,
    },
    operands: MSR_PRIMASK_OPERANDS,
    setup: setup_msr_primask,
    execute: execute_thumb16,
    properties: MSR_PRIMASK_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 89 — MRS / MSR CONTROL (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Read/write the CONTROL special register (sysm = 20). Bits:
//   0: nPRIV (privilege)
//   1: SPSEL (active stack pointer)
//   2: FPCA  (floating-point context active)
//   3: SFPA  (secure FP active)
//
// MRS CONTROL: Rd = state.control (low 8 bits, zero-extended).
// MSR CONTROL: in Thread mode (which init_rp2350_state sets), nPRIV (bit0),
// SPSEL (bit1) and FPCA (bit2) are written from Rn. FPCA is software-writable
// when the FP extension is present (ARMv8-M), so it follows Rn<2>. SFPA
// (bit3, Secure) is preserved with no TrustZone. Thus
// state.control = (pre.control & 0x08) | (Rn & 0x07) when privileged. With
// nPRIV = 1 the write is ignored. In Handler mode the SPSEL write would be
// ignored, but our runner always starts in Thread mode.
//
// Encoding:
//   MRS: hw1 = 0xF3EF (fixed), hw2 = 1000 Rd sysm
//   MSR: hw1 = 1111 0011 1000 Rn, hw2 = 1000 1000 sysm
// With sysm = 20:
//   MRS u32 base = 0x8014_F3EF, Rd at u32 [27:24]
//   MSR u32 base = 0x8814_F380, Rn at u32 [3:0]

// ===== MRS CONTROL =====

const MRS_CONTROL_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_CONTROL_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_control",
        kind: OperandKind::Immediate { min: 0, max: 0x0F },
    },
];

fn setup_mrs_control(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.set_control(ops[1] as u8);
}

fn prop_mrs_control_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let expected = pre.reg.control() as u32;
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MRS Rd != pre.CONTROL (zero-extended u8)"))
    }
}

fn prop_mrs_control_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.control() == post.reg.control() {
        Ok(())
    } else {
        Err(PropFailure::new("MRS must not modify CONTROL"))
    }
}

const MRS_CONTROL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.CONTROL (zero-extended)",
        check: PropertyCheck::Custom(prop_mrs_control_result),
    },
    Property {
        name: "CONTROL unchanged",
        check: PropertyCheck::Custom(prop_mrs_control_unchanged),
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

pub const MRS_CONTROL: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, CONTROL (Thumb-32)",
    encoding: Encoding {
        base: 0x8014_F3EF,
        width: 4,
        operand_fields: MRS_CONTROL_FIELDS,
    },
    operands: MRS_CONTROL_OPERANDS,
    setup: setup_mrs_control,
    execute: execute_thumb16,
    properties: MRS_CONTROL_PROPERTIES,
};

// ===== MSR CONTROL =====

const MSR_CONTROL_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_CONTROL_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_control",
        kind: OperandKind::Immediate { min: 0, max: 0x0F },
    },
];

fn setup_msr_control(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
    state.reg.set_control(ops[2] as u8);
}

fn prop_msr_control_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    // Privileged Thread mode: MSR writes nPRIV (bit0), SPSEL (bit1) and FPCA
    // (bit2) from Rn (per ARMv8-M, FPCA is software-writable when the FP
    // extension is present). SFPA (bit3, Secure) is preserved. Unprivileged
    // Thread mode (pre nPRIV = 1) ignores the write (ARMv8-M MSR).
    let expected = if pre.reg.control() & 0x01 != 0 {
        pre.reg.control()
    } else {
        (pre.reg.control() & 0x08) | ((pre.reg.r[rn] as u8) & 0x07)
    };
    if post.reg.control() == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MSR CONTROL != (pre.CONTROL & 0x08) | (pre.Rn & 0x07) when privileged, pre.CONTROL otherwise (Thread mode)",
        ))
    }
}

const MSR_CONTROL_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "CONTROL == (pre.CONTROL & 0x08) | (pre.Rn & 0x07) if privileged, else unchanged (Thread mode)",
        check: PropertyCheck::Custom(prop_msr_control_result),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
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

pub const MSR_CONTROL: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR CONTROL, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8814_F380,
        width: 4,
        operand_fields: MSR_CONTROL_FIELDS,
    },
    operands: MSR_CONTROL_OPERANDS,
    setup: setup_msr_control,
    execute: execute_thumb16,
    properties: MSR_CONTROL_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 90 — MRS / MSR MSP (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Read/write the Main Stack Pointer (sysm = 8). MSP is the SP bank
// active in Handler mode and the default in Thread mode (when CONTROL
// bit 1 = 0).
//
// MRS MSP: Rd = state.sp_main (no alignment masking on read).
// MSR MSP: state.sp_main = pre.Rn & !0x3 (forces word alignment per
// ARMv8-M ARM C2.4.121). Other registers unaffected; sp_process is
// not touched.
//
// Encoding (sysm = 8):
//   MRS u32 base = 0x8008_F3EF, Rd at u32 [27:24]
//   MSR u32 base = 0x8808_F380, Rn at u32 [3:0]

// ===== MRS MSP =====

const MRS_MSP_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_MSP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_sp_main",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_mrs_msp(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.set_sp_main(ops[1] as u32);
}

fn prop_mrs_msp_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    if post.reg.r[rd] == pre.reg.sp_main() {
        Ok(())
    } else {
        Err(PropFailure::new("MRS Rd != pre.sp_main"))
    }
}

fn prop_mrs_msp_sp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.sp_main() == post.reg.sp_main() && pre.reg.sp_process() == post.reg.sp_process() {
        Ok(())
    } else {
        Err(PropFailure::new("MRS must not modify either SP bank"))
    }
}

const MRS_MSP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.sp_main",
        check: PropertyCheck::Custom(prop_mrs_msp_result),
    },
    Property {
        name: "sp_main / sp_process unchanged",
        check: PropertyCheck::Custom(prop_mrs_msp_sp_unchanged),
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

pub const MRS_MSP: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, MSP (Thumb-32)",
    encoding: Encoding {
        base: 0x8008_F3EF,
        width: 4,
        operand_fields: MRS_MSP_FIELDS,
    },
    operands: MRS_MSP_OPERANDS,
    setup: setup_mrs_msp,
    execute: execute_thumb16,
    properties: MRS_MSP_PROPERTIES,
};

// ===== MSR MSP =====

const MSR_MSP_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_MSP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_msr_msp(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
}

fn prop_msr_msp_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let expected = pre.reg.r[rn] & !0x3;
    if post.reg.sp_main() == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MSR sp_main != pre.Rn & !0x3"))
    }
}

fn prop_msr_msp_psp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.sp_process() == post.reg.sp_process() {
        Ok(())
    } else {
        Err(PropFailure::new("MSR MSP must not modify sp_process"))
    }
}

const MSR_MSP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "sp_main == pre.Rn & !0x3 (word-aligned)",
        check: PropertyCheck::Custom(prop_msr_msp_result),
    },
    Property {
        name: "sp_process unchanged",
        check: PropertyCheck::Custom(prop_msr_msp_psp_unchanged),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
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

pub const MSR_MSP: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR MSP, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8808_F380,
        width: 4,
        operand_fields: MSR_MSP_FIELDS,
    },
    operands: MSR_MSP_OPERANDS,
    setup: setup_msr_msp,
    execute: execute_thumb16,
    properties: MSR_MSP_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 91 — MRS / MSR PSP (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Read/write the Process Stack Pointer (sysm = 9). PSP is the SP bank
// active when CONTROL.SPSEL = 1 in Thread mode. The runner starts in
// Thread mode with SPSEL = 0 (MSP active) so PSP is the *inactive*
// bank during the MRS/MSR test — this is the symmetric companion to
// Step 90 (MSP).
//
// MRS PSP: Rd = state.sp_process.
// MSR PSP: state.sp_process = pre.Rn & !0x3 (word-aligned).
// sp_main is not touched.
//
// Encoding (sysm = 9):
//   MRS u32 base = 0x8009_F3EF, Rd at u32 [27:24]
//   MSR u32 base = 0x8809_F380, Rn at u32 [3:0]

// ===== MRS PSP =====

const MRS_PSP_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_PSP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_sp_process",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_mrs_psp(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.set_sp_process(ops[1] as u32);
}

fn prop_mrs_psp_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    if post.reg.r[rd] == pre.reg.sp_process() {
        Ok(())
    } else {
        Err(PropFailure::new("MRS Rd != pre.sp_process"))
    }
}

fn prop_mrs_psp_sp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.sp_main() == post.reg.sp_main() && pre.reg.sp_process() == post.reg.sp_process() {
        Ok(())
    } else {
        Err(PropFailure::new("MRS must not modify either SP bank"))
    }
}

const MRS_PSP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.sp_process",
        check: PropertyCheck::Custom(prop_mrs_psp_result),
    },
    Property {
        name: "sp_main / sp_process unchanged",
        check: PropertyCheck::Custom(prop_mrs_psp_sp_unchanged),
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

pub const MRS_PSP: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, PSP (Thumb-32)",
    encoding: Encoding {
        base: 0x8009_F3EF,
        width: 4,
        operand_fields: MRS_PSP_FIELDS,
    },
    operands: MRS_PSP_OPERANDS,
    setup: setup_mrs_psp,
    execute: execute_thumb16,
    properties: MRS_PSP_PROPERTIES,
};

// ===== MSR PSP =====

const MSR_PSP_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_PSP_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

fn setup_msr_psp(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
}

fn prop_msr_psp_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let expected = pre.reg.r[rn] & !0x3;
    if post.reg.sp_process() == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MSR sp_process != pre.Rn & !0x3"))
    }
}

fn prop_msr_psp_msp_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.sp_main() == post.reg.sp_main() {
        Ok(())
    } else {
        Err(PropFailure::new("MSR PSP must not modify sp_main"))
    }
}

const MSR_PSP_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "sp_process == pre.Rn & !0x3 (word-aligned)",
        check: PropertyCheck::Custom(prop_msr_psp_result),
    },
    Property {
        name: "sp_main unchanged",
        check: PropertyCheck::Custom(prop_msr_psp_msp_unchanged),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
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

pub const MSR_PSP: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR PSP, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8809_F380,
        width: 4,
        operand_fields: MSR_PSP_FIELDS,
    },
    operands: MSR_PSP_OPERANDS,
    setup: setup_msr_psp,
    execute: execute_thumb16,
    properties: MSR_PSP_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 92 — MRS / MSR APSR (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Read/write APSR (sysm = 0). Exercises the NZCV pack/unpack path
// through state.apsr <-> xPSR bits ([31:28] N/Z/C/V, plus Q at 27,
// GE at [19:16]).
//
// MRS APSR: Rd = state.apsr.to_xpsr_bits(). With Q/GE at default 0,
// the result is just (N<<31) | (Z<<30) | (C<<29) | (V<<28).
//
// MSR APSR: the encoding below has mask = 10, i.e. `MSR APSR_nzcvq, Rn`
// (the assembler's plain `MSR APSR, Rn`): N/Z/C/V/Q come from
// Rn[31:27] and GE is preserved (GE is only written by the DSP
// extension's `APSR_g` / `APSR_nzcvqg` masks, which have no spec yet —
// see cpu::dsp). The setup randomises the incoming GE so preservation
// is checked. sysm 0..=3 share the APSR write path.
//
// Encoding (sysm = 0, mask = 10):
//   MRS u32 base = 0x8000_F3EF, Rd at u32 [27:24]
//   MSR u32 base = 0x8800_F380, Rn at u32 [3:0]

// ===== MRS APSR =====

const MRS_APSR_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_APSR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_N",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_Z",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_V",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_mrs_apsr(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.apsr.n = ops[1] != 0;
    state.reg.apsr.z = ops[2] != 0;
    state.reg.apsr.c = ops[3] != 0;
    state.reg.apsr.v = ops[4] != 0;
}

fn prop_mrs_apsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let mut expected: u32 = 0;
    if pre.reg.apsr.n {
        expected |= 1 << 31;
    }
    if pre.reg.apsr.z {
        expected |= 1 << 30;
    }
    if pre.reg.apsr.c {
        expected |= 1 << 29;
    }
    if pre.reg.apsr.v {
        expected |= 1 << 28;
    }
    if pre.reg.apsr.q {
        expected |= 1 << 27;
    }
    expected |= ((pre.reg.apsr.ge & 0xF) as u32) << 16;
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MRS APSR Rd != xpsr packing of pre.APSR"))
    }
}

const MRS_APSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == xpsr_bits(pre.APSR)",
        check: PropertyCheck::Custom(prop_mrs_apsr_result),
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

pub const MRS_APSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, APSR (Thumb-32)",
    encoding: Encoding {
        base: 0x8000_F3EF,
        width: 4,
        operand_fields: MRS_APSR_FIELDS,
    },
    operands: MRS_APSR_OPERANDS,
    setup: setup_mrs_apsr,
    execute: execute_thumb16,
    properties: MRS_APSR_PROPERTIES,
};

// ===== MSR APSR =====

const MSR_APSR_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_APSR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_GE",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
];

fn setup_msr_apsr(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
    state.reg.apsr.ge = ops[2] as u8;
}

fn prop_msr_apsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let v = pre.reg.r[rn];
    let exp_n = v & (1 << 31) != 0;
    let exp_z = v & (1 << 30) != 0;
    let exp_c = v & (1 << 29) != 0;
    let exp_v = v & (1 << 28) != 0;
    let exp_q = v & (1 << 27) != 0;
    // mask = 10 (nzcvq): GE is preserved.
    let exp_ge = pre.reg.apsr.ge;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != exp_c
        || post.reg.apsr.v != exp_v
        || post.reg.apsr.q != exp_q
        || post.reg.apsr.ge != exp_ge
    {
        return Err(PropFailure::new(
            "MSR APSR_nzcvq: NZCVQ != pre.Rn[31:27] or GE not preserved",
        ));
    }
    Ok(())
}

const MSR_APSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "post.NZCVQ == pre.Rn[31:27], post.GE == pre.GE",
        check: PropertyCheck::Custom(prop_msr_apsr_result),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MSR_APSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR APSR, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8800_F380,
        width: 4,
        operand_fields: MSR_APSR_FIELDS,
    },
    operands: MSR_APSR_OPERANDS,
    setup: setup_msr_apsr,
    execute: execute_thumb16,
    properties: MSR_APSR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// ---------------------------------------------------------------------------
// Phase S-2 Step 106 — MRS IPSR (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Read the IPSR (Interrupt Program Status Register, sysm = 5). IPSR
// contains only the active exception number in bits [8:0]; the rest
// of the register is reserved-zero. Since the RP2350 emulator does
// not track exception numbers (deferred per the read_special_reg
// header), MRS Rd, IPSR always returns 0.
//
// Encoding (sysm = 5):
//   hw1 = 0xF3EF (fixed)
//   hw2 = 1000 Rd 00000101  (sysm = 5 baked into base)
//   Base u32 = 0x8005_F3EF, Rd at u32 [27:24]
//
// Operation:
//   Rd = 0  (exception number not modeled)
// PC += 4. No flag updates. No state changes.

const MRS_IPSR_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_IPSR_OPERANDS: &[OperandDef] = &[OperandDef {
    name: "Rd",
    kind: OperandKind::Register { max: 12 },
}];

fn setup_mrs_ipsr(_state: &mut CpuState, _bus: &mut MockBus, _ops: &[u64]) {}

fn prop_mrs_ipsr_result(_pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    if post.reg.r[rd] == 0 {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MRS IPSR Rd != 0 (exception number not modeled)",
        ))
    }
}

const MRS_IPSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == 0 (IPSR exception number not tracked)",
        check: PropertyCheck::Custom(prop_mrs_ipsr_result),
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

pub const MRS_IPSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, IPSR (Thumb-32)",
    encoding: Encoding {
        base: 0x8005_F3EF,
        width: 4,
        operand_fields: MRS_IPSR_FIELDS,
    },
    operands: MRS_IPSR_OPERANDS,
    setup: setup_mrs_ipsr,
    execute: execute_thumb16,
    properties: MRS_IPSR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 107 — MRS EPSR (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Read the EPSR (Execution Program Status Register, sysm = 6). EPSR
// contains the T bit (always 1 in Thumb) and the ITSTATE bits split
// across xPSR[26:25] (ITSTATE[1:0]) and xPSR[15:10] (ITSTATE[7:2]).
//
// MRS reads `state.xpsr() & ((1 << 24) | (0x3 << 25) | (0x3F << 10))`.
// The init_rp2350_state runner contract pins it_state = 0, but this
// spec restores the bit by overriding it_state via an env operand to
// exercise the EPSR pack/unpack across non-trivial ITSTATE values.
//
// Encoding (sysm = 6):
//   hw1 = 0xF3EF (fixed)
//   hw2 = 1000 Rd 00000110
//   Base u32 = 0x8006_F3EF, Rd at u32 [27:24]
//
// Operation:
//   Rd = (1 << 24) | ((it_state & 0x03) << 25) | ((it_state >> 2) << 10)
// PC += 4. No flag updates.

const MRS_EPSR_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_EPSR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_it_high",
        // Constrain the seeded ITSTATE to leave the low 4 bits zero — those
        // mean "currently inside an IT block", which the runner contract
        // (DESIGN.md §13.7 Exclusion K) excludes. The instruction must
        // execute unconditionally; non-zero low nibble would conditionally
        // skip MRS depending on the IT cond/mask.
        kind: OperandKind::Immediate { min: 0, max: 0x0F },
    },
];

fn setup_mrs_epsr(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.it_state = (ops[1] as u8) << 4;
}

fn prop_mrs_epsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let it = pre.reg.it_state as u32;
    let expected = (1u32 << 24) | ((it & 0x03) << 25) | (((it >> 2) & 0x3F) << 10);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MRS EPSR Rd != T bit | ITSTATE pack"))
    }
}

fn prop_mrs_epsr_it_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.it_state == post.reg.it_state {
        Ok(())
    } else {
        Err(PropFailure::new("MRS must not modify ITSTATE"))
    }
}

const MRS_EPSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == T bit | ITSTATE pack(pre.it_state)",
        check: PropertyCheck::Custom(prop_mrs_epsr_result),
    },
    Property {
        name: "ITSTATE unchanged",
        check: PropertyCheck::Custom(prop_mrs_epsr_it_unchanged),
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

pub const MRS_EPSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, EPSR (Thumb-32)",
    encoding: Encoding {
        base: 0x8006_F3EF,
        width: 4,
        operand_fields: MRS_EPSR_FIELDS,
    },
    operands: MRS_EPSR_OPERANDS,
    setup: setup_mrs_epsr,
    execute: execute_thumb16,
    properties: MRS_EPSR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 108 — MRS xPSR (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Read the full xPSR (sysm = 3). Combines APSR (NZCV/Q/GE) + EPSR
// (T bit + ITSTATE) + IPSR (exception number, always 0 in this
// emulator). This is the most comprehensive special-register read,
// exercising the full xpsr() bit-pack pipeline.
//
// Layout (per ARMv8-M ARM):
//   bits [31:28] = N Z C V
//   bit  [27]    = Q
//   bits [26:25] = ITSTATE[1:0]
//   bit  [24]    = T   (always 1 in Thumb)
//   bits [19:16] = GE[3:0]
//   bits [15:10] = ITSTATE[7:2]
//   bits [8:0]   = exception number  (not modeled → 0)
//
// The init_it_high env operand toggles ITSTATE[7:4] across all 16
// values with ITSTATE[3:0]=0 to satisfy the IT-block-inactive runner
// contract (DESIGN.md §13.7 Exclusion K).
//
// Encoding (sysm = 3):
//   Base u32 = 0x8003_F3EF, Rd at u32 [27:24]
//
// Operation:
//   Rd = pack(N,Z,C,V,Q,GE) | (T<<24) | (ITSTATE pack) | 0 (IPSR)

const MRS_XPSR_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_XPSR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_N",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_Z",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_C",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_V",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
    OperandDef {
        name: "init_it_high",
        kind: OperandKind::Immediate { min: 0, max: 0x0F },
    },
];

fn setup_mrs_xpsr(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.apsr.n = ops[1] != 0;
    state.reg.apsr.z = ops[2] != 0;
    state.reg.apsr.c = ops[3] != 0;
    state.reg.apsr.v = ops[4] != 0;
    state.reg.it_state = (ops[5] as u8) << 4;
}

fn prop_mrs_xpsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let mut expected: u32 = 0;
    if pre.reg.apsr.n {
        expected |= 1 << 31;
    }
    if pre.reg.apsr.z {
        expected |= 1 << 30;
    }
    if pre.reg.apsr.c {
        expected |= 1 << 29;
    }
    if pre.reg.apsr.v {
        expected |= 1 << 28;
    }
    if pre.reg.apsr.q {
        expected |= 1 << 27;
    }
    expected |= ((pre.reg.apsr.ge & 0xF) as u32) << 16;
    expected |= 1 << 24; // T bit always set
    let it = pre.reg.it_state as u32;
    expected |= (it & 0x03) << 25;
    expected |= ((it >> 2) & 0x3F) << 10;
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MRS xPSR Rd != APSR | T | ITSTATE pack"))
    }
}

const MRS_XPSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == xpsr_bits(pre)",
        check: PropertyCheck::Custom(prop_mrs_xpsr_result),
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

pub const MRS_XPSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, xPSR (Thumb-32)",
    encoding: Encoding {
        base: 0x8003_F3EF,
        width: 4,
        operand_fields: MRS_XPSR_FIELDS,
    },
    operands: MRS_XPSR_OPERANDS,
    setup: setup_mrs_xpsr,
    execute: execute_thumb16,
    properties: MRS_XPSR_PROPERTIES,
};
// ---------------------------------------------------------------------------
// Phase S-2 Step 109 — MSR xPSR (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// Write APSR via the xPSR sysm encoding (sysm = 3). Per the
// executor's write_special_reg, sysm = 0..=3 all map to a single
// APSR write path. EPSR and IPSR portions of
// the value are ignored. So MSR xPSR / MSR EAPSR / MSR IAPSR have
// identical observable effect to MSR APSR (mask = 10: NZCVQ written,
// GE preserved).
//
// This spec exists to confirm the runner correctly threads the
// sysm = 3 encoding through to the same APSR-write semantics, and
// to extend MSR coverage beyond just sysm = 0.
//
// Encoding (sysm = 3):
//   Base u32 = 0x8803_F380, Rn at u32 [3:0]
//
// Operation (mask = 10, nzcvq):
//   post.NZCVQ = pre.Rn[31:27], post.GE = pre.GE
// PC += 4. Rn unchanged. ITSTATE / EPSR / IPSR untouched.

const MSR_XPSR_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_XPSR_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_GE",
        kind: OperandKind::Immediate { min: 0, max: 15 },
    },
];

fn setup_msr_xpsr(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
    state.reg.apsr.ge = ops[2] as u8;
}

fn prop_msr_xpsr_result(pre: &CpuState, post: &CpuState, ops: &[u64]) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let v = pre.reg.r[rn];
    let exp_n = v & (1 << 31) != 0;
    let exp_z = v & (1 << 30) != 0;
    let exp_c = v & (1 << 29) != 0;
    let exp_v = v & (1 << 28) != 0;
    let exp_q = v & (1 << 27) != 0;
    // mask = 10 (nzcvq): GE is preserved.
    let exp_ge = pre.reg.apsr.ge;
    if post.reg.apsr.n != exp_n
        || post.reg.apsr.z != exp_z
        || post.reg.apsr.c != exp_c
        || post.reg.apsr.v != exp_v
        || post.reg.apsr.q != exp_q
        || post.reg.apsr.ge != exp_ge
    {
        return Err(PropFailure::new(
            "MSR xPSR_nzcvq: NZCVQ != pre.Rn[31:27] or GE not preserved",
        ));
    }
    Ok(())
}

const MSR_XPSR_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "post.NZCVQ == pre.Rn[31:27], post.GE == pre.GE",
        check: PropertyCheck::Custom(prop_msr_xpsr_result),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
    },
    Property {
        name: "PC advances by 4",
        check: PropertyCheck::PcAdvanceBytes(4),
    },
];

pub const MSR_XPSR: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR xPSR, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8803_F380,
        width: 4,
        operand_fields: MSR_XPSR_FIELDS,
    },
    operands: MSR_XPSR_OPERANDS,
    setup: setup_msr_xpsr,
    execute: execute_thumb16,
    properties: MSR_XPSR_PROPERTIES,
};

// ---------------------------------------------------------------------------
// S-4 follow-up ⑤ — MRS / MSR BASEPRI (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// BASEPRI (sysm = 17) clamps the effective execution priority. Per
// ARMv8-M ARM B5.2.3, only the upper nibble (bits [7:4]) is implemented
// on RP2350; the lower 4 bits are RES0. MRS returns the raw 8-bit
// value zero-extended; MSR writes `value & 0xF0` (low nibble cleared).
//
// Encoding (sysm = 17):
//   MRS u32 base = 0x8011_F3EF, Rd at u32 [27:24]
//   MSR u32 base = 0x8811_F380, Rn at u32 [3:0]

// ===== MRS BASEPRI =====

const MRS_BASEPRI_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_BASEPRI_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_basepri",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

fn setup_mrs_basepri(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.basepri = ops[1] as u8;
}

fn prop_mrs_basepri_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let expected = pre.reg.basepri as u32;
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MRS Rd != pre.BASEPRI (zero-extended u8)"))
    }
}

fn prop_mrs_basepri_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.basepri == post.reg.basepri {
        Ok(())
    } else {
        Err(PropFailure::new("MRS must not modify BASEPRI"))
    }
}

const MRS_BASEPRI_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.BASEPRI (zero-extended)",
        check: PropertyCheck::Custom(prop_mrs_basepri_result),
    },
    Property {
        name: "BASEPRI unchanged",
        check: PropertyCheck::Custom(prop_mrs_basepri_unchanged),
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

pub const MRS_BASEPRI: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, BASEPRI (Thumb-32)",
    encoding: Encoding {
        base: 0x8011_F3EF,
        width: 4,
        operand_fields: MRS_BASEPRI_FIELDS,
    },
    operands: MRS_BASEPRI_OPERANDS,
    setup: setup_mrs_basepri,
    execute: execute_thumb16,
    properties: MRS_BASEPRI_PROPERTIES,
};

// ===== MRS BASEPRI_MAX =====
//
// sysm = 18 reads the same underlying basepri value (ARMv8-M ARM B5.2.3:
// "BASEPRI_MAX is equivalent to BASEPRI for reads"). The encoding base
// differs (0x8012_F3EF instead of 0x8011_F3EF); the prop is identical
// to MRS BASEPRI.

const MRS_BASEPRI_MAX_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_BASEPRI_MAX_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_basepri",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

const MRS_BASEPRI_MAX_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.BASEPRI (zero-extended; BASEPRI_MAX aliases BASEPRI for reads)",
        check: PropertyCheck::Custom(prop_mrs_basepri_result),
    },
    Property {
        name: "BASEPRI unchanged",
        check: PropertyCheck::Custom(prop_mrs_basepri_unchanged),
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

pub const MRS_BASEPRI_MAX: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, BASEPRI_MAX (Thumb-32)",
    encoding: Encoding {
        base: 0x8012_F3EF,
        width: 4,
        operand_fields: MRS_BASEPRI_MAX_FIELDS,
    },
    operands: MRS_BASEPRI_MAX_OPERANDS,
    setup: setup_mrs_basepri,
    execute: execute_thumb16,
    properties: MRS_BASEPRI_MAX_PROPERTIES,
};

// ===== MSR BASEPRI =====
//
// Write the BASEPRI register. RP2350 implements bits [7:4] only;
// bits [3:0] are RES0 (writes are discarded). PC += 4. Rn unchanged.

const MSR_BASEPRI_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_BASEPRI_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_basepri",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

fn setup_msr_basepri(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
    state.reg.basepri = ops[2] as u8;
}

fn prop_msr_basepri_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let expected = (pre.reg.r[rn] as u8) & 0xF0;
    if post.reg.basepri == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MSR BASEPRI != (pre.Rn as u8) & 0xF0 (lower nibble RES0)",
        ))
    }
}

const MSR_BASEPRI_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "BASEPRI == (pre.Rn as u8) & 0xF0",
        check: PropertyCheck::Custom(prop_msr_basepri_result),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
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

pub const MSR_BASEPRI: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR BASEPRI, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8811_F380,
        width: 4,
        operand_fields: MSR_BASEPRI_FIELDS,
    },
    operands: MSR_BASEPRI_OPERANDS,
    setup: setup_msr_basepri,
    execute: execute_thumb16,
    properties: MSR_BASEPRI_PROPERTIES,
};

// ===== MSR BASEPRI_MAX =====
//
// ARMv8-M ARM B5.2.3: BASEPRI_MAX writes only commit when they make the
// priority boost *stronger*. Concretely (with values masked to 0xF0):
//   - if new_val == 0          → no-op (write discarded)
//   - else if cur == 0         → commit (going from "no boost" to active)
//   - else if new_val < cur    → commit (stronger boost = lower number)
//   - else                     → no-op
//
// We provoke all three commit/no-commit paths by sweeping init_basepri
// (current value, 0..=0xFF) across init_Rn's low 8 bits (new value).

const MSR_BASEPRI_MAX_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_BASEPRI_MAX_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_basepri",
        kind: OperandKind::Immediate { min: 0, max: 0xFF },
    },
];

fn setup_msr_basepri_max(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
    state.reg.basepri = ops[2] as u8;
}

fn prop_msr_basepri_max_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let new_val = (pre.reg.r[rn] as u8) & 0xF0;
    let cur = pre.reg.basepri;
    let expected = if new_val != 0 && (cur == 0 || new_val < cur) {
        new_val
    } else {
        cur
    };
    if post.reg.basepri == expected {
        Ok(())
    } else {
        Err(PropFailure::new(
            "MSR BASEPRI_MAX strict-stronger rule violated",
        ))
    }
}

const MSR_BASEPRI_MAX_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "BASEPRI = new if strict-stronger (new!=0 && (cur==0 || new<cur)), else cur",
        check: PropertyCheck::Custom(prop_msr_basepri_max_result),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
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

pub const MSR_BASEPRI_MAX: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR BASEPRI_MAX, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8812_F380,
        width: 4,
        operand_fields: MSR_BASEPRI_MAX_FIELDS,
    },
    operands: MSR_BASEPRI_MAX_OPERANDS,
    setup: setup_msr_basepri_max,
    execute: execute_thumb16,
    properties: MSR_BASEPRI_MAX_PROPERTIES,
};

// ---------------------------------------------------------------------------
// S-4 follow-up ⑤ — MRS / MSR FAULTMASK (Thumb-32, M33-only)
// ---------------------------------------------------------------------------
//
// FAULTMASK (sysm = 19) is a 1-bit mask that blocks all programmable
// IRQs (modelled as boost-to-priority-(-1) in the NVIC). MRS returns
// the bit zero-extended; MSR writes the low bit of Rn.
//
// Encoding (sysm = 19):
//   MRS u32 base = 0x8013_F3EF, Rd at u32 [27:24]
//   MSR u32 base = 0x8813_F380, Rn at u32 [3:0]

// ===== MRS FAULTMASK =====

const MRS_FAULTMASK_FIELDS: &[OperandField] = &[OperandField {
    name: "Rd",
    bits: &[BitRange { lsb: 24, width: 4 }],
}];

const MRS_FAULTMASK_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_faultmask",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_mrs_faultmask(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    state.reg.faultmask = ops[1] != 0;
}

fn prop_mrs_faultmask_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rd = ops[0] as usize;
    let expected = u32::from(pre.reg.faultmask);
    if post.reg.r[rd] == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MRS Rd != u32::from(pre.FAULTMASK)"))
    }
}

fn prop_mrs_faultmask_unchanged(
    pre: &CpuState,
    post: &CpuState,
    _ops: &[u64],
) -> Result<(), PropFailure> {
    if pre.reg.faultmask == post.reg.faultmask {
        Ok(())
    } else {
        Err(PropFailure::new("MRS must not modify FAULTMASK"))
    }
}

const MRS_FAULTMASK_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "Rd == pre.FAULTMASK (0 or 1)",
        check: PropertyCheck::Custom(prop_mrs_faultmask_result),
    },
    Property {
        name: "FAULTMASK unchanged",
        check: PropertyCheck::Custom(prop_mrs_faultmask_unchanged),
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

pub const MRS_FAULTMASK: InstructionSpec<CpuState> = InstructionSpec {
    name: "MRS Rd, FAULTMASK (Thumb-32)",
    encoding: Encoding {
        base: 0x8013_F3EF,
        width: 4,
        operand_fields: MRS_FAULTMASK_FIELDS,
    },
    operands: MRS_FAULTMASK_OPERANDS,
    setup: setup_mrs_faultmask,
    execute: execute_thumb16,
    properties: MRS_FAULTMASK_PROPERTIES,
};

// ===== MSR FAULTMASK =====

const MSR_FAULTMASK_FIELDS: &[OperandField] = &[OperandField {
    name: "Rn",
    bits: &[BitRange { lsb: 0, width: 4 }],
}];

const MSR_FAULTMASK_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rn",
        kind: OperandKind::Register { max: 12 },
    },
    OperandDef {
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_faultmask",
        kind: OperandKind::Immediate { min: 0, max: 1 },
    },
];

fn setup_msr_faultmask(state: &mut CpuState, _bus: &mut MockBus, ops: &[u64]) {
    let rn = ops[0] as usize;
    state.reg.r[rn] = ops[1] as u32;
    state.reg.faultmask = ops[2] != 0;
}

fn prop_msr_faultmask_result(
    pre: &CpuState,
    post: &CpuState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let rn = ops[0] as usize;
    let expected = (pre.reg.r[rn] & 1) != 0;
    if post.reg.faultmask == expected {
        Ok(())
    } else {
        Err(PropFailure::new("MSR FAULTMASK != (pre.Rn & 1) != 0"))
    }
}

const MSR_FAULTMASK_PROPERTIES: &[Property<CpuState>] = &[
    Property {
        name: "FAULTMASK == (pre.Rn & 1) != 0",
        check: PropertyCheck::Custom(prop_msr_faultmask_result),
    },
    Property {
        name: "Rn unchanged",
        check: PropertyCheck::RegUnchanged { reg_op: 0 },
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

pub const MSR_FAULTMASK: InstructionSpec<CpuState> = InstructionSpec {
    name: "MSR FAULTMASK, Rn (Thumb-32)",
    encoding: Encoding {
        base: 0x8813_F380,
        width: 4,
        operand_fields: MSR_FAULTMASK_FIELDS,
    },
    operands: MSR_FAULTMASK_OPERANDS,
    setup: setup_msr_faultmask,
    execute: execute_thumb16,
    properties: MSR_FAULTMASK_PROPERTIES,
};

/// Matcher wiring for this family. Co-located with the spec consts so a
/// new spec without a `MatchEntry` is visible in the same diff (S-D1;
/// a missing wiring once hid a 2.06M-word decoder-only gap).
pub const THUMB32_SYSREG_MATCH_ENTRIES: &[MatchEntry<CpuState>] = &[
    match_entry(&MRS_PRIMASK),
    match_entry(&MSR_PRIMASK),
    match_entry(&MRS_CONTROL),
    match_entry(&MSR_CONTROL),
    match_entry(&MRS_MSP),
    match_entry(&MSR_MSP),
    match_entry(&MRS_PSP),
    match_entry(&MSR_PSP),
    match_entry(&MRS_APSR),
    match_entry(&MSR_APSR),
    match_entry(&MRS_IPSR),
    match_entry(&MRS_EPSR),
    match_entry(&MRS_XPSR),
    match_entry(&MSR_XPSR),
    match_entry(&MRS_BASEPRI),
    match_entry(&MRS_BASEPRI_MAX),
    match_entry(&MSR_BASEPRI),
    match_entry(&MSR_BASEPRI_MAX),
    match_entry(&MRS_FAULTMASK),
    match_entry(&MSR_FAULTMASK),
];
