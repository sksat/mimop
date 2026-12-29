/// Decoded Thumb instruction for Cortex-M0+.
///
/// Each variant carries instruction-specific fields and the instruction width
/// (2 bytes for Thumb-16, 4 bytes for Thumb-32).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodedInsn {
    // === Shift/Move (imm) ===
    LslImm {
        rd: u8,
        rm: u8,
        imm5: u8,
    },
    LsrImm {
        rd: u8,
        rm: u8,
        imm5: u8,
    },
    AsrImm {
        rd: u8,
        rm: u8,
        imm5: u8,
    },

    // === Add/Sub (3-reg / imm3) ===
    AddReg3 {
        rd: u8,
        rn: u8,
        rm: u8,
    },
    SubReg3 {
        rd: u8,
        rn: u8,
        rm: u8,
    },
    AddImm3 {
        rd: u8,
        rn: u8,
        imm3: u8,
    },
    SubImm3 {
        rd: u8,
        rn: u8,
        imm3: u8,
    },

    // === Mov/Cmp/Add/Sub (imm8) ===
    MovImm {
        rd: u8,
        imm8: u8,
    },
    CmpImm {
        rn: u8,
        imm8: u8,
    },
    AddImm8 {
        rdn: u8,
        imm8: u8,
    },
    SubImm8 {
        rdn: u8,
        imm8: u8,
    },

    // === Data processing (register) ===
    AndReg {
        rdn: u8,
        rm: u8,
    },
    EorReg {
        rdn: u8,
        rm: u8,
    },
    LslReg {
        rdn: u8,
        rs: u8,
    },
    LsrReg {
        rdn: u8,
        rs: u8,
    },
    AsrReg {
        rdn: u8,
        rs: u8,
    },
    AdcReg {
        rdn: u8,
        rm: u8,
    },
    SbcReg {
        rdn: u8,
        rm: u8,
    },
    RorReg {
        rdn: u8,
        rs: u8,
    },
    TstReg {
        rn: u8,
        rm: u8,
    },
    RsbImm {
        rd: u8,
        rn: u8,
    }, // NEG: Rd = 0 - Rn
    CmpReg {
        rn: u8,
        rm: u8,
    },
    CmnReg {
        rn: u8,
        rm: u8,
    },
    OrrReg {
        rdn: u8,
        rm: u8,
    },
    MulReg {
        rdn: u8,
        rn: u8,
    },
    BicReg {
        rdn: u8,
        rm: u8,
    },
    MvnReg {
        rd: u8,
        rm: u8,
    },

    // === High register / branch exchange ===
    AddRegHigh {
        rd: u8,
        rm: u8,
    }, // ADD Rd, Rm (one or both high)
    CmpRegHigh {
        rn: u8,
        rm: u8,
    },
    MovRegHigh {
        rd: u8,
        rm: u8,
    }, // MOV Rd, Rm (no flags)
    Bx {
        rm: u8,
    },
    Blx {
        rm: u8,
    },

    // === Load/Store ===
    LdrLiteral {
        rt: u8,
        imm8: u8,
    }, // LDR Rt, [PC, #imm8*4]
    LdrReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    LdrhReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    LdrbReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    LdrshReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    LdrsbReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    StrReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    StrhReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    StrbReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    LdrImm {
        rt: u8,
        rn: u8,
        imm5: u8,
    },
    StrImm {
        rt: u8,
        rn: u8,
        imm5: u8,
    },
    LdrbImm {
        rt: u8,
        rn: u8,
        imm5: u8,
    },
    StrbImm {
        rt: u8,
        rn: u8,
        imm5: u8,
    },
    LdrhImm {
        rt: u8,
        rn: u8,
        imm5: u8,
    },
    StrhImm {
        rt: u8,
        rn: u8,
        imm5: u8,
    },
    LdrSpImm {
        rt: u8,
        imm8: u8,
    }, // LDR Rt, [SP, #imm8*4]
    StrSpImm {
        rt: u8,
        imm8: u8,
    }, // STR Rt, [SP, #imm8*4]

    // === Load/Store Multiple ===
    Ldm {
        rn: u8,
        register_list: u8,
    },
    Stm {
        rn: u8,
        register_list: u8,
    },

    // === Stack (PUSH/POP) ===
    Push {
        register_list: u8,
        lr: bool,
    },
    Pop {
        register_list: u8,
        pc: bool,
    },

    // === ADR / ADD SP ===
    Adr {
        rd: u8,
        imm8: u8,
    }, // ADR Rd, label (PC-relative)
    AddSpImm {
        rd: u8,
        imm8: u8,
    }, // ADD Rd, SP, #imm8*4
    AdjustSpAdd {
        imm7: u8,
    }, // ADD SP, SP, #imm7*4
    AdjustSpSub {
        imm7: u8,
    }, // SUB SP, SP, #imm7*4

    // === Extend / Reverse ===
    Sxth {
        rd: u8,
        rm: u8,
    },
    Sxtb {
        rd: u8,
        rm: u8,
    },
    Uxth {
        rd: u8,
        rm: u8,
    },
    Uxtb {
        rd: u8,
        rm: u8,
    },
    Rev {
        rd: u8,
        rm: u8,
    },
    Rev16 {
        rd: u8,
        rm: u8,
    },
    Revsh {
        rd: u8,
        rm: u8,
    },

    // === Branch ===
    BranchCond {
        cond: u8,
        imm8: i32,
    }, // B<cond> label
    BranchUncond {
        imm11: i32,
    }, // B label
    Svc {
        imm8: u8,
    },
    Bl {
        offset: i32,
    }, // BL label (32-bit)

    // === Misc ===
    Breakpoint {
        imm8: u8,
    },
    Nop,
    Sev,
    Wfe,
    Wfi,
    Yield,
    Cpsie,
    Cpsid,
    Mrs {
        rd: u8,
        sysm: u8,
    }, // 32-bit
    Msr {
        rn: u8,
        sysm: u8,
    }, // 32-bit
    Dmb, // 32-bit
    Dsb, // 32-bit
    Isb, // 32-bit

    /// Undefined instruction.
    Undefined {
        halfword: u16,
    },
}

impl DecodedInsn {
    /// Instruction width in bytes (2 for Thumb-16, 4 for Thumb-32).
    pub fn width(&self) -> u32 {
        match self {
            DecodedInsn::Bl { .. }
            | DecodedInsn::Mrs { .. }
            | DecodedInsn::Msr { .. }
            | DecodedInsn::Dmb
            | DecodedInsn::Dsb
            | DecodedInsn::Isb => 4,
            _ => 2,
        }
    }

    /// Discriminant-only "kind" of this decoded instruction.
    ///
    /// Used by tests and tooling that need to compare or aggregate
    /// instructions by class without depending on operand fields. The
    /// match is exhaustive, so adding a new `DecodedInsn` variant
    /// breaks compilation here — exactly the refactor-safety we want
    /// (vs. parsing `Debug` output, which silently breaks on rename).
    pub fn kind(&self) -> InsnKind {
        match self {
            DecodedInsn::LslImm { .. } => InsnKind::LslImm,
            DecodedInsn::LsrImm { .. } => InsnKind::LsrImm,
            DecodedInsn::AsrImm { .. } => InsnKind::AsrImm,
            DecodedInsn::AddReg3 { .. } => InsnKind::AddReg3,
            DecodedInsn::SubReg3 { .. } => InsnKind::SubReg3,
            DecodedInsn::AddImm3 { .. } => InsnKind::AddImm3,
            DecodedInsn::SubImm3 { .. } => InsnKind::SubImm3,
            DecodedInsn::MovImm { .. } => InsnKind::MovImm,
            DecodedInsn::CmpImm { .. } => InsnKind::CmpImm,
            DecodedInsn::AddImm8 { .. } => InsnKind::AddImm8,
            DecodedInsn::SubImm8 { .. } => InsnKind::SubImm8,
            DecodedInsn::AndReg { .. } => InsnKind::AndReg,
            DecodedInsn::EorReg { .. } => InsnKind::EorReg,
            DecodedInsn::LslReg { .. } => InsnKind::LslReg,
            DecodedInsn::LsrReg { .. } => InsnKind::LsrReg,
            DecodedInsn::AsrReg { .. } => InsnKind::AsrReg,
            DecodedInsn::AdcReg { .. } => InsnKind::AdcReg,
            DecodedInsn::SbcReg { .. } => InsnKind::SbcReg,
            DecodedInsn::RorReg { .. } => InsnKind::RorReg,
            DecodedInsn::TstReg { .. } => InsnKind::TstReg,
            DecodedInsn::RsbImm { .. } => InsnKind::RsbImm,
            DecodedInsn::CmpReg { .. } => InsnKind::CmpReg,
            DecodedInsn::CmnReg { .. } => InsnKind::CmnReg,
            DecodedInsn::OrrReg { .. } => InsnKind::OrrReg,
            DecodedInsn::MulReg { .. } => InsnKind::MulReg,
            DecodedInsn::BicReg { .. } => InsnKind::BicReg,
            DecodedInsn::MvnReg { .. } => InsnKind::MvnReg,
            DecodedInsn::AddRegHigh { .. } => InsnKind::AddRegHigh,
            DecodedInsn::CmpRegHigh { .. } => InsnKind::CmpRegHigh,
            DecodedInsn::MovRegHigh { .. } => InsnKind::MovRegHigh,
            DecodedInsn::Bx { .. } => InsnKind::Bx,
            DecodedInsn::Blx { .. } => InsnKind::Blx,
            DecodedInsn::LdrLiteral { .. } => InsnKind::LdrLiteral,
            DecodedInsn::LdrReg { .. } => InsnKind::LdrReg,
            DecodedInsn::LdrhReg { .. } => InsnKind::LdrhReg,
            DecodedInsn::LdrbReg { .. } => InsnKind::LdrbReg,
            DecodedInsn::LdrshReg { .. } => InsnKind::LdrshReg,
            DecodedInsn::LdrsbReg { .. } => InsnKind::LdrsbReg,
            DecodedInsn::StrReg { .. } => InsnKind::StrReg,
            DecodedInsn::StrhReg { .. } => InsnKind::StrhReg,
            DecodedInsn::StrbReg { .. } => InsnKind::StrbReg,
            DecodedInsn::LdrImm { .. } => InsnKind::LdrImm,
            DecodedInsn::StrImm { .. } => InsnKind::StrImm,
            DecodedInsn::LdrbImm { .. } => InsnKind::LdrbImm,
            DecodedInsn::StrbImm { .. } => InsnKind::StrbImm,
            DecodedInsn::LdrhImm { .. } => InsnKind::LdrhImm,
            DecodedInsn::StrhImm { .. } => InsnKind::StrhImm,
            DecodedInsn::LdrSpImm { .. } => InsnKind::LdrSpImm,
            DecodedInsn::StrSpImm { .. } => InsnKind::StrSpImm,
            DecodedInsn::AddSpImm { .. } => InsnKind::AddSpImm,
            DecodedInsn::Adr { .. } => InsnKind::Adr,
            DecodedInsn::AdjustSpAdd { .. } => InsnKind::AdjustSpAdd,
            DecodedInsn::AdjustSpSub { .. } => InsnKind::AdjustSpSub,
            DecodedInsn::Sxth { .. } => InsnKind::Sxth,
            DecodedInsn::Sxtb { .. } => InsnKind::Sxtb,
            DecodedInsn::Uxth { .. } => InsnKind::Uxth,
            DecodedInsn::Uxtb { .. } => InsnKind::Uxtb,
            DecodedInsn::Rev { .. } => InsnKind::Rev,
            DecodedInsn::Rev16 { .. } => InsnKind::Rev16,
            DecodedInsn::Revsh { .. } => InsnKind::Revsh,
            DecodedInsn::Push { .. } => InsnKind::Push,
            DecodedInsn::Pop { .. } => InsnKind::Pop,
            DecodedInsn::Stm { .. } => InsnKind::Stm,
            DecodedInsn::Ldm { .. } => InsnKind::Ldm,
            DecodedInsn::Bl { .. } => InsnKind::Bl,
            DecodedInsn::BranchUncond { .. } => InsnKind::BranchUncond,
            DecodedInsn::BranchCond { .. } => InsnKind::BranchCond,
            DecodedInsn::Svc { .. } => InsnKind::Svc,
            DecodedInsn::Breakpoint { .. } => InsnKind::Breakpoint,
            DecodedInsn::Nop => InsnKind::Nop,
            DecodedInsn::Yield => InsnKind::Yield,
            DecodedInsn::Wfe => InsnKind::Wfe,
            DecodedInsn::Wfi => InsnKind::Wfi,
            DecodedInsn::Sev => InsnKind::Sev,
            DecodedInsn::Cpsid => InsnKind::Cpsid,
            DecodedInsn::Cpsie => InsnKind::Cpsie,
            DecodedInsn::Mrs { .. } => InsnKind::Mrs,
            DecodedInsn::Msr { .. } => InsnKind::Msr,
            DecodedInsn::Dmb => InsnKind::Dmb,
            DecodedInsn::Dsb => InsnKind::Dsb,
            DecodedInsn::Isb => InsnKind::Isb,
            DecodedInsn::Undefined { .. } => InsnKind::Undefined,
        }
    }
}

/// Discriminant-only enum for `DecodedInsn`.
///
/// Mirrors the variant names of `DecodedInsn` without operand fields,
/// so it can be used as a hash/comparison key. Useful for snapshot
/// tests, coverage histograms, and any tool that needs to bucket
/// instructions by class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum InsnKind {
    // Shift / move (imm)
    LslImm,
    LsrImm,
    AsrImm,
    // Add/sub (3-reg / imm3)
    AddReg3,
    SubReg3,
    AddImm3,
    SubImm3,
    // Mov/Cmp/Add/Sub (imm8)
    MovImm,
    CmpImm,
    AddImm8,
    SubImm8,
    // Data processing (register)
    AndReg,
    EorReg,
    LslReg,
    LsrReg,
    AsrReg,
    AdcReg,
    SbcReg,
    RorReg,
    TstReg,
    RsbImm,
    CmpReg,
    CmnReg,
    OrrReg,
    MulReg,
    BicReg,
    MvnReg,
    // Special data / branch
    AddRegHigh,
    CmpRegHigh,
    MovRegHigh,
    Bx,
    Blx,
    // Load/store (literal / register / immediate)
    LdrLiteral,
    LdrReg,
    LdrhReg,
    LdrbReg,
    LdrshReg,
    LdrsbReg,
    StrReg,
    StrhReg,
    StrbReg,
    LdrImm,
    StrImm,
    LdrbImm,
    StrbImm,
    LdrhImm,
    StrhImm,
    LdrSpImm,
    StrSpImm,
    AddSpImm,
    Adr,
    AdjustSpAdd,
    AdjustSpSub,
    // Misc 16-bit
    Sxth,
    Sxtb,
    Uxth,
    Uxtb,
    Rev,
    Rev16,
    Revsh,
    Push,
    Pop,
    Stm,
    Ldm,
    // Branches / SVC / BKPT / hints
    Bl,
    BranchUncond,
    BranchCond,
    Svc,
    Breakpoint,
    Nop,
    Yield,
    Wfe,
    Wfi,
    Sev,
    Cpsid,
    Cpsie,
    // System
    Mrs,
    Msr,
    Dmb,
    Dsb,
    Isb,
    // Sentinel
    Undefined,
}

/// Error from instruction decoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// Need the second halfword for a 32-bit instruction.
    Need32BitSecondHalf,
}

/// Check if a halfword is the first half of a 32-bit Thumb instruction.
pub fn is_32bit_prefix(hw: u16) -> bool {
    let top5 = hw >> 11;
    top5 == 0b11101 || top5 == 0b11110 || top5 == 0b11111
}

/// Decode a Thumb instruction from one or two halfwords.
///
/// For 16-bit instructions, pass `hw2 = None`.
/// For 32-bit instructions (when `is_32bit_prefix(hw1)` is true), pass the second halfword.
pub fn decode(hw1: u16, hw2: Option<u16>) -> Result<DecodedInsn, DecodeError> {
    if is_32bit_prefix(hw1) {
        let hw2 = hw2.ok_or(DecodeError::Need32BitSecondHalf)?;
        return decode_32bit(hw1, hw2);
    }
    Ok(decode_16bit(hw1))
}

fn decode_16bit(hw: u16) -> DecodedInsn {
    let top6 = hw >> 10;
    match top6 {
        // 00 0000..00 0101: LSL/LSR/ASR imm
        0b000000..=0b000101 => {
            let op = (hw >> 11) & 0x03;
            let imm5 = ((hw >> 6) & 0x1F) as u8;
            let rm = ((hw >> 3) & 0x07) as u8;
            let rd = (hw & 0x07) as u8;
            match op {
                0b00 => DecodedInsn::LslImm { rd, rm, imm5 },
                0b01 => DecodedInsn::LsrImm { rd, rm, imm5 },
                0b10 => DecodedInsn::AsrImm { rd, rm, imm5 },
                _ => unreachable!(),
            }
        }

        // 00 0110..00 0111: ADD/SUB (3-reg and imm3)
        0b000110 | 0b000111 => {
            let is_imm = (hw >> 10) & 1 != 0;
            let is_sub = (hw >> 9) & 1 != 0;
            let rm_imm = ((hw >> 6) & 0x07) as u8;
            let rn = ((hw >> 3) & 0x07) as u8;
            let rd = (hw & 0x07) as u8;
            match (is_imm, is_sub) {
                (false, false) => DecodedInsn::AddReg3 { rd, rn, rm: rm_imm },
                (false, true) => DecodedInsn::SubReg3 { rd, rn, rm: rm_imm },
                (true, false) => DecodedInsn::AddImm3 {
                    rd,
                    rn,
                    imm3: rm_imm,
                },
                (true, true) => DecodedInsn::SubImm3 {
                    rd,
                    rn,
                    imm3: rm_imm,
                },
            }
        }

        // 00 1000..00 1111: MOV/CMP/ADD/SUB imm8
        0b001000..=0b001111 => {
            let op = (hw >> 11) & 0x03;
            let rdn = ((hw >> 8) & 0x07) as u8;
            let imm8 = (hw & 0xFF) as u8;
            match op {
                0b00 => DecodedInsn::MovImm { rd: rdn, imm8 },
                0b01 => DecodedInsn::CmpImm { rn: rdn, imm8 },
                0b10 => DecodedInsn::AddImm8 { rdn, imm8 },
                0b11 => DecodedInsn::SubImm8 { rdn, imm8 },
                _ => unreachable!(),
            }
        }

        // 01 0000: Data processing (register)
        0b010000 => decode_data_processing_reg(hw),

        // 01 0001: High register / BX / BLX
        0b010001 => {
            let op = (hw >> 8) & 0x03;
            let d_bit = (hw >> 7) & 1;
            let rm = ((hw >> 3) & 0x0F) as u8;
            let rd_low = (hw & 0x07) as u8;
            let rd = (d_bit << 3 | rd_low as u16) as u8;
            match op {
                0b00 => DecodedInsn::AddRegHigh { rd, rm },
                0b01 => DecodedInsn::CmpRegHigh { rn: rd, rm },
                0b10 => DecodedInsn::MovRegHigh { rd, rm },
                0b11 => {
                    if hw & 0x80 != 0 {
                        DecodedInsn::Blx { rm }
                    } else {
                        DecodedInsn::Bx { rm }
                    }
                }
                _ => unreachable!(),
            }
        }

        // 01 0010..01 0011: LDR (literal) — PC-relative
        0b010010 | 0b010011 => {
            let rt = ((hw >> 8) & 0x07) as u8;
            let imm8 = (hw & 0xFF) as u8;
            DecodedInsn::LdrLiteral { rt, imm8 }
        }

        // 01 01xx: Load/Store register offset
        0b010100..=0b010111 => decode_load_store_reg(hw),

        // 01 10 0x: STR/LDR (imm5, word)
        0b011000..=0b011011 => {
            let is_load = (hw >> 11) & 1 != 0;
            let imm5 = ((hw >> 6) & 0x1F) as u8;
            let rn = ((hw >> 3) & 0x07) as u8;
            let rt = (hw & 0x07) as u8;
            if is_load {
                DecodedInsn::LdrImm { rt, rn, imm5 }
            } else {
                DecodedInsn::StrImm { rt, rn, imm5 }
            }
        }

        // 01 11 xx: STRB/LDRB (imm5)
        0b011100..=0b011111 => {
            let is_load = (hw >> 11) & 1 != 0;
            let imm5 = ((hw >> 6) & 0x1F) as u8;
            let rn = ((hw >> 3) & 0x07) as u8;
            let rt = (hw & 0x07) as u8;
            if is_load {
                DecodedInsn::LdrbImm { rt, rn, imm5 }
            } else {
                DecodedInsn::StrbImm { rt, rn, imm5 }
            }
        }

        // 10 00 0x: STRH/LDRH (imm5)
        0b100000..=0b100011 => {
            let is_load = (hw >> 11) & 1 != 0;
            let imm5 = ((hw >> 6) & 0x1F) as u8;
            let rn = ((hw >> 3) & 0x07) as u8;
            let rt = (hw & 0x07) as u8;
            if is_load {
                DecodedInsn::LdrhImm { rt, rn, imm5 }
            } else {
                DecodedInsn::StrhImm { rt, rn, imm5 }
            }
        }

        // 10 0100..10 0111: STR/LDR (SP-relative)
        0b100100..=0b100111 => {
            let is_load = (hw >> 11) & 1 != 0;
            let rt = ((hw >> 8) & 0x07) as u8;
            let imm8 = (hw & 0xFF) as u8;
            if is_load {
                DecodedInsn::LdrSpImm { rt, imm8 }
            } else {
                DecodedInsn::StrSpImm { rt, imm8 }
            }
        }

        // 10 1000..10 1011: ADR / ADD Rd, SP, #imm8
        0b101000 | 0b101001 => {
            let rd = ((hw >> 8) & 0x07) as u8;
            let imm8 = (hw & 0xFF) as u8;
            DecodedInsn::Adr { rd, imm8 }
        }
        0b101010 | 0b101011 => {
            let rd = ((hw >> 8) & 0x07) as u8;
            let imm8 = (hw & 0xFF) as u8;
            DecodedInsn::AddSpImm { rd, imm8 }
        }

        // 10 11xx: Misc instructions
        0b101100..=0b101111 => decode_misc(hw),

        // 11 0000..11 0001: STM
        0b110000 | 0b110001 => {
            let rn = ((hw >> 8) & 0x07) as u8;
            let register_list = (hw & 0xFF) as u8;
            DecodedInsn::Stm { rn, register_list }
        }

        // 11 0010..11 0011: LDM
        0b110010 | 0b110011 => {
            let rn = ((hw >> 8) & 0x07) as u8;
            let register_list = (hw & 0xFF) as u8;
            DecodedInsn::Ldm { rn, register_list }
        }

        // 11 01xx: Conditional branch / SVC
        0b110100..=0b110111 => {
            let cond = ((hw >> 8) & 0x0F) as u8;
            let imm8 = (hw & 0xFF) as u8;
            if cond == 0b1110 {
                // Permanently undefined
                DecodedInsn::Undefined { halfword: hw }
            } else if cond == 0b1111 {
                DecodedInsn::Svc { imm8 }
            } else {
                let offset = sign_extend(imm8 as u32, 8) << 1;
                DecodedInsn::BranchCond { cond, imm8: offset }
            }
        }

        // 11 1000..11 1001: Unconditional branch
        0b111000 | 0b111001 => {
            let imm11 = (hw & 0x7FF) as u32;
            let offset = sign_extend(imm11, 11) << 1;
            DecodedInsn::BranchUncond { imm11: offset }
        }

        _ => DecodedInsn::Undefined { halfword: hw },
    }
}

fn decode_data_processing_reg(hw: u16) -> DecodedInsn {
    let op = (hw >> 6) & 0x0F;
    let rm = ((hw >> 3) & 0x07) as u8;
    let rdn = (hw & 0x07) as u8;
    match op {
        0b0000 => DecodedInsn::AndReg { rdn, rm },
        0b0001 => DecodedInsn::EorReg { rdn, rm },
        0b0010 => DecodedInsn::LslReg { rdn, rs: rm },
        0b0011 => DecodedInsn::LsrReg { rdn, rs: rm },
        0b0100 => DecodedInsn::AsrReg { rdn, rs: rm },
        0b0101 => DecodedInsn::AdcReg { rdn, rm },
        0b0110 => DecodedInsn::SbcReg { rdn, rm },
        0b0111 => DecodedInsn::RorReg { rdn, rs: rm },
        0b1000 => DecodedInsn::TstReg { rn: rdn, rm },
        0b1001 => DecodedInsn::RsbImm { rd: rdn, rn: rm },
        0b1010 => DecodedInsn::CmpReg { rn: rdn, rm },
        0b1011 => DecodedInsn::CmnReg { rn: rdn, rm },
        0b1100 => DecodedInsn::OrrReg { rdn, rm },
        0b1101 => DecodedInsn::MulReg { rdn, rn: rm },
        0b1110 => DecodedInsn::BicReg { rdn, rm },
        0b1111 => DecodedInsn::MvnReg { rd: rdn, rm },
        _ => unreachable!(),
    }
}

fn decode_load_store_reg(hw: u16) -> DecodedInsn {
    let op = (hw >> 9) & 0x07;
    let rm = ((hw >> 6) & 0x07) as u8;
    let rn = ((hw >> 3) & 0x07) as u8;
    let rt = (hw & 0x07) as u8;
    match op {
        0b000 => DecodedInsn::StrReg { rt, rn, rm },
        0b001 => DecodedInsn::StrhReg { rt, rn, rm },
        0b010 => DecodedInsn::StrbReg { rt, rn, rm },
        0b011 => DecodedInsn::LdrsbReg { rt, rn, rm },
        0b100 => DecodedInsn::LdrReg { rt, rn, rm },
        0b101 => DecodedInsn::LdrhReg { rt, rn, rm },
        0b110 => DecodedInsn::LdrbReg { rt, rn, rm },
        0b111 => DecodedInsn::LdrshReg { rt, rn, rm },
        _ => unreachable!(),
    }
}

fn decode_misc(hw: u16) -> DecodedInsn {
    // ADD SP, #imm7 / SUB SP, #imm7
    if hw >> 8 == 0b10110000 {
        let imm7 = (hw & 0x7F) as u8;
        if hw & (1 << 7) == 0 {
            return DecodedInsn::AdjustSpAdd { imm7 };
        } else {
            return DecodedInsn::AdjustSpSub { imm7 };
        }
    }

    // PUSH / POP
    if hw >> 9 == 0b10110100 >> 1 {
        // PUSH {regs, LR?}
        let register_list = (hw & 0xFF) as u8;
        let lr = hw & (1 << 8) != 0;
        return DecodedInsn::Push { register_list, lr };
    }
    if hw >> 9 == 0b10111100 >> 1 {
        // POP {regs, PC?}
        let register_list = (hw & 0xFF) as u8;
        let pc = hw & (1 << 8) != 0;
        return DecodedInsn::Pop { register_list, pc };
    }

    // Sign/zero extend, byte reverse
    // Opcode is in bits [11:6]; bits [5:3] = Rm, bits [2:0] = Rd
    {
        let ext_op = (hw >> 6) & 0x3F;
        let rm = ((hw >> 3) & 0x07) as u8;
        let rd = (hw & 0x07) as u8;
        match ext_op {
            0b001000 => return DecodedInsn::Sxth { rd, rm },
            0b001001 => return DecodedInsn::Sxtb { rd, rm },
            0b001010 => return DecodedInsn::Uxth { rd, rm },
            0b001011 => return DecodedInsn::Uxtb { rd, rm },
            0b101000 => return DecodedInsn::Rev { rd, rm },
            0b101001 => return DecodedInsn::Rev16 { rd, rm },
            0b101011 => return DecodedInsn::Revsh { rd, rm },
            _ => {}
        }
    }

    // Hints (NOP, SEV, WFE, WFI, YIELD)
    if hw >> 8 == 0b10111111 {
        let hint = hw & 0xFF;
        // The space of IT, which Armv6-M does not have (DDI 0419C Table A5-7).
        if hint & 0x0F != 0 {
            return DecodedInsn::Undefined { halfword: hw };
        }
        return match hint {
            0x00 => DecodedInsn::Nop,
            0x10 => DecodedInsn::Yield,
            0x20 => DecodedInsn::Wfe,
            0x30 => DecodedInsn::Wfi,
            0x40 => DecodedInsn::Sev,
            _ => DecodedInsn::Nop, // other hints treated as NOP
        };
    }

    // CPS (CPSIE / CPSID)
    if hw >> 5 == 0b10110110011 {
        if hw & (1 << 4) != 0 {
            return DecodedInsn::Cpsid;
        } else {
            return DecodedInsn::Cpsie;
        }
    }

    // BKPT
    if hw >> 8 == 0b10111110 {
        let imm8 = (hw & 0xFF) as u8;
        return DecodedInsn::Breakpoint { imm8 };
    }

    DecodedInsn::Undefined { halfword: hw }
}

fn decode_32bit(hw1: u16, hw2: u16) -> Result<DecodedInsn, DecodeError> {
    let op1 = (hw1 >> 11) & 0x03;
    let combined = ((hw1 as u32) << 16) | hw2 as u32;

    // BL: 11110 S imm10 | 11 J1 1 J2 imm11
    if op1 == 0b10 && (hw2 >> 14) == 0b11 && (hw2 & (1 << 12)) != 0 {
        let s = ((hw1 >> 10) & 1) as u32;
        let imm10 = (hw1 & 0x3FF) as u32;
        let j1 = ((hw2 >> 13) & 1) as u32;
        let j2 = ((hw2 >> 11) & 1) as u32;
        let imm11 = (hw2 & 0x7FF) as u32;

        let i1 = !(j1 ^ s) & 1;
        let i2 = !(j2 ^ s) & 1;
        let imm = (s << 24) | (i1 << 23) | (i2 << 22) | (imm10 << 12) | (imm11 << 1);
        let offset = sign_extend(imm, 25);
        return Ok(DecodedInsn::Bl { offset });
    }

    // System instructions: 11110011101111111000111101011111 = DSB etc.
    // MRS: 11110011 1110 1111 1000 dddd ssssssss
    // MSR: 11110011 1000 nnnn 1000 1000 ssssssss
    if (combined >> 20) == 0xF3E && (hw2 >> 12) == 0x8 {
        // MRS
        let rd = ((hw2 >> 8) & 0xF) as u8;
        let sysm = (hw2 & 0xFF) as u8;
        return Ok(DecodedInsn::Mrs { rd, sysm });
    }
    if (combined >> 20) == 0xF38 && (hw2 & 0xFF00) == 0x8800 {
        // MSR
        let rn = (hw1 & 0xF) as u8;
        let sysm = (hw2 & 0xFF) as u8;
        return Ok(DecodedInsn::Msr { rn, sysm });
    }

    // DSB/DMB/ISB
    if hw1 == 0xF3BF {
        return Ok(match hw2 {
            w if w & 0xFFF0 == 0x8F40 => DecodedInsn::Dsb,
            w if w & 0xFFF0 == 0x8F50 => DecodedInsn::Dmb,
            w if w & 0xFFF0 == 0x8F60 => DecodedInsn::Isb,
            _ => DecodedInsn::Undefined { halfword: hw1 },
        });
    }

    Ok(DecodedInsn::Undefined { halfword: hw1 })
}

/// Sign-extend a value from `bits` width to i32.
fn sign_extend(value: u32, bits: u32) -> i32 {
    let shift = 32 - bits;
    ((value << shift) as i32) >> shift
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_movs_imm() {
        assert_eq!(
            decode(0x202A, None).unwrap(),
            DecodedInsn::MovImm { rd: 0, imm8: 42 }
        );
    }

    #[test]
    fn decode_mov_high_reg() {
        // MOV R0, R1 (4608)
        assert_eq!(
            decode(0x4608, None).unwrap(),
            DecodedInsn::MovRegHigh { rd: 0, rm: 1 }
        );
    }

    #[test]
    fn decode_mov_high_dest() {
        // MOV R8, R3 (4698)
        assert_eq!(
            decode(0x4698, None).unwrap(),
            DecodedInsn::MovRegHigh { rd: 8, rm: 3 }
        );
    }

    #[test]
    fn decode_adds_imm3() {
        // ADDS R0, R1, #1 (1C48)
        assert_eq!(
            decode(0x1C48, None).unwrap(),
            DecodedInsn::AddImm3 {
                rd: 0,
                rn: 1,
                imm3: 1
            }
        );
    }

    #[test]
    fn decode_adds_reg3() {
        // ADDS R0, R1, R2 (1888)
        assert_eq!(
            decode(0x1888, None).unwrap(),
            DecodedInsn::AddReg3 {
                rd: 0,
                rn: 1,
                rm: 2
            }
        );
    }

    #[test]
    fn decode_adds_imm8() {
        // ADDS R0, #100 (3064)
        assert_eq!(
            decode(0x3064, None).unwrap(),
            DecodedInsn::AddImm8 { rdn: 0, imm8: 100 }
        );
    }

    #[test]
    fn decode_add_sp_imm() {
        // ADD SP, #0x10 (B004)
        assert_eq!(
            decode(0xB004, None).unwrap(),
            DecodedInsn::AdjustSpAdd { imm7: 4 }
        );
    }

    #[test]
    fn decode_ldr_imm() {
        // LDR R0, [R1, #0] (6808)
        assert_eq!(
            decode(0x6808, None).unwrap(),
            DecodedInsn::LdrImm {
                rt: 0,
                rn: 1,
                imm5: 0
            }
        );
    }

    #[test]
    fn decode_str_imm() {
        // STR R0, [R1, #0] (6008)
        assert_eq!(
            decode(0x6008, None).unwrap(),
            DecodedInsn::StrImm {
                rt: 0,
                rn: 1,
                imm5: 0
            }
        );
    }

    #[test]
    fn decode_ands() {
        // ANDS R0, R1 (4008)
        assert_eq!(
            decode(0x4008, None).unwrap(),
            DecodedInsn::AndReg { rdn: 0, rm: 1 }
        );
    }

    #[test]
    fn decode_eors() {
        assert_eq!(
            decode(0x4048, None).unwrap(),
            DecodedInsn::EorReg { rdn: 0, rm: 1 }
        );
    }

    #[test]
    fn decode_orrs() {
        assert_eq!(
            decode(0x4308, None).unwrap(),
            DecodedInsn::OrrReg { rdn: 0, rm: 1 }
        );
    }

    #[test]
    fn decode_bics() {
        assert_eq!(
            decode(0x4388, None).unwrap(),
            DecodedInsn::BicReg { rdn: 0, rm: 1 }
        );
    }

    #[test]
    fn decode_mvns() {
        assert_eq!(
            decode(0x43C8, None).unwrap(),
            DecodedInsn::MvnReg { rd: 0, rm: 1 }
        );
    }

    #[test]
    fn decode_tst() {
        assert_eq!(
            decode(0x4208, None).unwrap(),
            DecodedInsn::TstReg { rn: 0, rm: 1 }
        );
    }

    #[test]
    fn decode_lsls_imm() {
        // LSLS R0, R1, #1 (0048)
        assert_eq!(
            decode(0x0048, None).unwrap(),
            DecodedInsn::LslImm {
                rd: 0,
                rm: 1,
                imm5: 1
            }
        );
    }

    #[test]
    fn decode_lsrs_imm() {
        // LSRS R0, R1, #1 (0848)
        assert_eq!(
            decode(0x0848, None).unwrap(),
            DecodedInsn::LsrImm {
                rd: 0,
                rm: 1,
                imm5: 1
            }
        );
    }

    #[test]
    fn decode_asrs_imm() {
        assert_eq!(
            decode(0x1048, None).unwrap(),
            DecodedInsn::AsrImm {
                rd: 0,
                rm: 1,
                imm5: 1
            }
        );
    }

    #[test]
    fn decode_branch_uncond() {
        // B +0 (E000)
        assert_eq!(
            decode(0xE000, None).unwrap(),
            DecodedInsn::BranchUncond { imm11: 0 }
        );
    }

    #[test]
    fn decode_branch_forward() {
        // B +10 (E005): offset = 5 << 1 = 10
        assert_eq!(
            decode(0xE005, None).unwrap(),
            DecodedInsn::BranchUncond { imm11: 10 }
        );
    }

    #[test]
    fn decode_branch_backward() {
        // B -4 (E7FD): imm11 = 0x7FD, sign_extend(0x7FD, 11) = -3, << 1 = -6
        let insn = decode(0xE7FD, None).unwrap();
        assert!(matches!(insn, DecodedInsn::BranchUncond { imm11: -6 }));
    }

    #[test]
    fn decode_beq() {
        // BEQ +6 (D003)
        assert_eq!(
            decode(0xD003, None).unwrap(),
            DecodedInsn::BranchCond { cond: 0, imm8: 6 }
        );
    }

    #[test]
    fn decode_bne() {
        assert_eq!(
            decode(0xD103, None).unwrap(),
            DecodedInsn::BranchCond { cond: 1, imm8: 6 }
        );
    }

    #[test]
    fn decode_bx() {
        // BX R1 (4708)
        assert_eq!(decode(0x4708, None).unwrap(), DecodedInsn::Bx { rm: 1 });
    }

    #[test]
    fn decode_bl() {
        // BL +0x100 (F000 F880)
        let insn = decode(0xF000, Some(0xF880)).unwrap();
        match insn {
            DecodedInsn::Bl { offset } => assert_eq!(offset, 0x100),
            other => panic!("expected Bl, got {:?}", other),
        }
    }

    #[test]
    fn decode_nop() {
        assert_eq!(decode(0xBF00, None).unwrap(), DecodedInsn::Nop);
    }

    #[test]
    fn decode_sev() {
        assert_eq!(decode(0xBF40, None).unwrap(), DecodedInsn::Sev);
    }

    #[test]
    fn decode_wfe() {
        assert_eq!(decode(0xBF20, None).unwrap(), DecodedInsn::Wfe);
    }

    #[test]
    fn decode_wfi() {
        assert_eq!(decode(0xBF30, None).unwrap(), DecodedInsn::Wfi);
    }

    #[test]
    fn decode_dmb() {
        assert_eq!(decode(0xF3BF, Some(0x8F5F)).unwrap(), DecodedInsn::Dmb);
    }

    #[test]
    fn decode_dsb() {
        assert_eq!(decode(0xF3BF, Some(0x8F4F)).unwrap(), DecodedInsn::Dsb);
    }

    #[test]
    fn decode_isb() {
        assert_eq!(decode(0xF3BF, Some(0x8F6F)).unwrap(), DecodedInsn::Isb);
    }

    #[test]
    fn decode_ldrb_imm() {
        assert_eq!(
            decode(0x7808, None).unwrap(),
            DecodedInsn::LdrbImm {
                rt: 0,
                rn: 1,
                imm5: 0
            }
        );
    }

    #[test]
    fn decode_strb_imm() {
        assert_eq!(
            decode(0x7008, None).unwrap(),
            DecodedInsn::StrbImm {
                rt: 0,
                rn: 1,
                imm5: 0
            }
        );
    }

    #[test]
    fn decode_ldrh_imm() {
        assert_eq!(
            decode(0x8808, None).unwrap(),
            DecodedInsn::LdrhImm {
                rt: 0,
                rn: 1,
                imm5: 0
            }
        );
    }

    #[test]
    fn decode_strh_imm() {
        assert_eq!(
            decode(0x8008, None).unwrap(),
            DecodedInsn::StrhImm {
                rt: 0,
                rn: 1,
                imm5: 0
            }
        );
    }

    #[test]
    fn decode_cmp_imm() {
        // CMP R0, #42 (282A) — from cmp.toml
        assert_eq!(
            decode(0x282A, None).unwrap(),
            DecodedInsn::CmpImm { rn: 0, imm8: 42 }
        );
    }

    #[test]
    fn instruction_width() {
        assert_eq!(decode(0x202A, None).unwrap().width(), 2);
        assert_eq!(decode(0xF000, Some(0xF880)).unwrap().width(), 4);
        assert_eq!(decode(0xF3BF, Some(0x8F5F)).unwrap().width(), 4);
    }

    #[test]
    fn is_32bit_prefix_works() {
        assert!(!is_32bit_prefix(0x202A)); // MOVS
        assert!(is_32bit_prefix(0xF000)); // BL first half
        assert!(is_32bit_prefix(0xF3BF)); // DSB/DMB/ISB first half
    }

    #[test]
    fn sign_extend_positive() {
        assert_eq!(sign_extend(5, 8), 5);
    }

    #[test]
    fn sign_extend_negative() {
        assert_eq!(sign_extend(0xFF, 8), -1);
        assert_eq!(sign_extend(0xFD, 8), -3);
    }
}
