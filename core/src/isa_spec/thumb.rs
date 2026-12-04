//! Shared Thumb-16 encoding scaffolding (S-independent pure data).
//!
//! These consts describe *encodings*, not CPU behaviour — `OperandField`
//! / `OperandDef` carry no `S` (CPU state) parameter — so identical
//! copies previously lived in both `soc/rp2040` and `soc/rp2350`. The
//! Thumb-16 base subset is encoding-identical between Cortex-M0+ and
//! Cortex-M33, which is what makes this sharing sound (2026-06 refactor,
//! S-C).
//!
//! Deliberately *not* shared: setup fns, property fns, and the spec
//! macros that reference `CpuState` fields — those stay SoC-local so
//! `core` never grows an implicit dependency on a SoC's register layout
//! (smart-friend review, 2026-06).

use crate::isa_spec::{BitRange, OperandDef, OperandField, OperandKind};

/// APSR flag IDs for [`crate::isa_spec::CpuSnapshot::flag`].
pub const FLAG_N: u8 = 0;
pub const FLAG_Z: u8 = 1;
pub const FLAG_C: u8 = 2;
pub const FLAG_V: u8 = 3;

/// 3-register Thumb-16 form (ADDS/SUBS reg3): Rd, Rn, Rm at bits
/// `[2:0]`, `[5:3]`, `[8:6]`.
pub const REG3_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rd",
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

pub const REG3_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rd",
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
        name: "init_Rn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];

/// 2-register read-modify-write Thumb-16 form (ANDS/EORS/ORRS/BICS/
/// ADCS/SBCS/MULS): Rdn at bits `[2:0]`, Rm at bits `[5:3]`.
pub const REG2_RDN_FIELDS: &[OperandField] = &[
    OperandField {
        name: "Rdn",
        bits: &[BitRange { lsb: 0, width: 3 }],
    },
    OperandField {
        name: "Rm",
        bits: &[BitRange { lsb: 3, width: 3 }],
    },
];

pub const REG2_RDN_OPERANDS: &[OperandDef] = &[
    OperandDef {
        name: "Rdn",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "Rm",
        kind: OperandKind::Register { max: 7 },
    },
    OperandDef {
        name: "init_Rdn",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
    OperandDef {
        name: "init_Rm",
        kind: OperandKind::Immediate {
            min: 0,
            max: u32::MAX as u64,
        },
    },
];
