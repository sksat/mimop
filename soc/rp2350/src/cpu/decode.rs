/// Decode error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// Need second halfword for 32-bit instruction but none provided.
    Need32BitHalfword,
}

/// Decoded Cortex-M33 (ARMv8-M Thumb-2) instruction.
///
/// This is a new implementation — NOT an extension of the M0+ decoder.
/// The Thumb-2 32-bit encoding space is fundamentally different.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodedInsn {
    // --- Thumb-16: Shift (imm5) ---
    /// LSLS Rd, Rm, #imm5 (imm5==0 encodes MOVS Rd, Rm with flag update)
    LslImm { rd: u8, rm: u8, imm5: u8 },
    /// LSRS Rd, Rm, #imm5 (imm5==0 means shift by 32)
    LsrImm { rd: u8, rm: u8, imm5: u8 },
    /// ASRS Rd, Rm, #imm5 (imm5==0 means shift by 32)
    AsrImm { rd: u8, rm: u8, imm5: u8 },

    // --- Thumb-16: Add/Sub (3-reg / imm3) ---
    /// ADDS Rd, Rn, Rm
    AddReg3 { rd: u8, rn: u8, rm: u8 },
    /// SUBS Rd, Rn, Rm
    SubReg3 { rd: u8, rn: u8, rm: u8 },
    /// ADDS Rd, Rn, #imm3
    AddImm3 { rd: u8, rn: u8, imm3: u8 },
    /// SUBS Rd, Rn, #imm3
    SubImm3 { rd: u8, rn: u8, imm3: u8 },

    // --- Thumb-16: Mov/Cmp/Add/Sub (imm8) ---
    /// MOVS Rd, #imm8
    MovsImm8 { rd: u8, imm8: u8 },
    /// CMP Rn, #imm8
    CmpImm8 { rn: u8, imm8: u8 },
    /// ADDS Rdn, #imm8
    AddImm8 { rdn: u8, imm8: u8 },
    /// SUBS Rdn, #imm8
    SubImm8 { rdn: u8, imm8: u8 },

    // --- Thumb-16: Data processing (register, opcode bits [9:6]) ---
    /// ANDS Rdn, Rm
    AndReg { rdn: u8, rm: u8 },
    /// EORS Rdn, Rm
    EorReg { rdn: u8, rm: u8 },
    /// LSLS Rdn, Rs (register shift amount)
    LslReg { rdn: u8, rs: u8 },
    /// LSRS Rdn, Rs
    LsrReg { rdn: u8, rs: u8 },
    /// ASRS Rdn, Rs
    AsrReg { rdn: u8, rs: u8 },
    /// ADCS Rdn, Rm (add with carry)
    AdcReg { rdn: u8, rm: u8 },
    /// SBCS Rdn, Rm (subtract with carry)
    SbcReg { rdn: u8, rm: u8 },
    /// RORS Rdn, Rs
    RorReg { rdn: u8, rs: u8 },
    /// TST Rn, Rm (AND, discard result)
    TstReg { rn: u8, rm: u8 },
    /// RSBS Rd, Rn, #0 (NEG)
    RsbImm { rd: u8, rn: u8 },
    /// CMP Rn, Rm (low register)
    CmpReg { rn: u8, rm: u8 },
    /// CMN Rn, Rm
    CmnReg { rn: u8, rm: u8 },
    /// ORRS Rdn, Rm
    OrrReg { rdn: u8, rm: u8 },
    /// MULS Rdn, Rn
    MulReg { rdn: u8, rn: u8 },
    /// BICS Rdn, Rm
    BicReg { rdn: u8, rm: u8 },
    /// MVNS Rd, Rm
    MvnReg { rd: u8, rm: u8 },

    // --- Thumb-16: Special data / high register ---
    /// ADD Rd, Rm (high register, no flags; Rd or Rm may be PC)
    AddRegHigh { rd: u8, rm: u8 },
    /// CMP Rn, Rm (high register, T2 encoding)
    CmpRegHigh { rn: u8, rm: u8 },
    /// MOV Rd, Rm (high register, no flags; Rd or Rm may be PC)
    MovRegHigh { rd: u8, rm: u8 },

    // --- Thumb-16: Sign/zero extend ---
    /// SXTH Rd, Rm (sign-extend halfword to word)
    Sxth { rd: u8, rm: u8 },
    /// SXTB Rd, Rm (sign-extend byte to word)
    Sxtb { rd: u8, rm: u8 },
    /// UXTH Rd, Rm (zero-extend halfword)
    Uxth { rd: u8, rm: u8 },
    /// UXTB Rd, Rm (zero-extend byte)
    Uxtb { rd: u8, rm: u8 },

    // --- Thumb-16: Reverse bytes ---
    /// REV Rd, Rm (reverse word bytes)
    Rev { rd: u8, rm: u8 },
    /// REV16 Rd, Rm (reverse bytes in each halfword)
    Rev16 { rd: u8, rm: u8 },
    /// REVSH Rd, Rm (reverse bytes of low halfword, sign-extend)
    Revsh { rd: u8, rm: u8 },

    /// Undefined / not yet decoded instruction.
    Undefined { halfword: u16 },
}

impl DecodedInsn {
    /// Instruction width in bytes (2 for 16-bit, 4 for 32-bit).
    pub fn width(&self) -> u32 {
        // All current instructions are 16-bit Thumb
        2
    }
}

/// Check if a halfword is a 32-bit instruction prefix.
///
/// Per ARMv8-M: top 5 bits == 0b11101, 0b11110, or 0b11111.
pub fn is_32bit_prefix(hw: u16) -> bool {
    let top5 = hw >> 11;
    top5 == 0b11101 || top5 == 0b11110 || top5 == 0b11111
}

/// Decode one Thumb instruction.
///
/// `hw1` is the first halfword. `hw2` is `Some` if `hw1` is a 32-bit prefix.
pub fn decode(hw1: u16, hw2: Option<u16>) -> Result<DecodedInsn, DecodeError> {
    if is_32bit_prefix(hw1) {
        let _hw2 = hw2.ok_or(DecodeError::Need32BitHalfword)?;
        // 32-bit instructions will be added in Step 6+
        Ok(DecodedInsn::Undefined { halfword: hw1 })
    } else {
        Ok(decode_16bit(hw1))
    }
}

/// Decode a 16-bit Thumb instruction. Always succeeds (unknown → Undefined).
fn decode_16bit(hw: u16) -> DecodedInsn {
    // Dispatch on bits [15:12] for misc group, then fall back to bits [15:13].
    if hw >> 12 == 0b1011 {
        return decode_misc_16bit(hw);
    }

    let op = hw >> 13; // bits [15:13]
    match op {
        0b000 => decode_shift_add_sub(hw),
        0b001 => decode_mov_cmp_add_sub_imm8(hw),
        0b010 => decode_data_special_branch(hw),
        _ => DecodedInsn::Undefined { halfword: hw },
    }
}

/// Bits [15:13] = 000: Shift (imm), Add, Sub
fn decode_shift_add_sub(hw: u16) -> DecodedInsn {
    let op = (hw >> 11) & 0x03; // bits [12:11]
    let rd = (hw & 0x07) as u8;
    let rm_or_rn = ((hw >> 3) & 0x07) as u8;
    let imm5 = ((hw >> 6) & 0x1F) as u8;

    match op {
        0b00 => DecodedInsn::LslImm {
            rd,
            rm: rm_or_rn,
            imm5,
        },
        0b01 => DecodedInsn::LsrImm {
            rd,
            rm: rm_or_rn,
            imm5,
        },
        0b10 => DecodedInsn::AsrImm {
            rd,
            rm: rm_or_rn,
            imm5,
        },
        0b11 => {
            // Add/subtract
            let op2 = (hw >> 9) & 0x03; // bits [10:9]
            let rn = rm_or_rn;
            match op2 {
                0b00 => {
                    let rm = ((hw >> 6) & 0x07) as u8;
                    DecodedInsn::AddReg3 { rd, rn, rm }
                }
                0b01 => {
                    let rm = ((hw >> 6) & 0x07) as u8;
                    DecodedInsn::SubReg3 { rd, rn, rm }
                }
                0b10 => {
                    let imm3 = ((hw >> 6) & 0x07) as u8;
                    DecodedInsn::AddImm3 { rd, rn, imm3 }
                }
                0b11 => {
                    let imm3 = ((hw >> 6) & 0x07) as u8;
                    DecodedInsn::SubImm3 { rd, rn, imm3 }
                }
                _ => unreachable!(),
            }
        }
        _ => unreachable!(),
    }
}

/// Bits [15:13] = 001: MOV/CMP/ADD/SUB imm8
fn decode_mov_cmp_add_sub_imm8(hw: u16) -> DecodedInsn {
    let op = (hw >> 11) & 0x03; // bits [12:11]
    let rd = ((hw >> 8) & 0x07) as u8; // bits [10:8]
    let imm8 = (hw & 0xFF) as u8;

    match op {
        0b00 => DecodedInsn::MovsImm8 { rd, imm8 },
        0b01 => DecodedInsn::CmpImm8 { rn: rd, imm8 },
        0b10 => DecodedInsn::AddImm8 { rdn: rd, imm8 },
        0b11 => DecodedInsn::SubImm8 { rdn: rd, imm8 },
        _ => unreachable!(),
    }
}

/// Bits [15:13] = 010: Data processing, special data, branch
fn decode_data_special_branch(hw: u16) -> DecodedInsn {
    let top6 = hw >> 10; // bits [15:10]

    match top6 {
        0b010000 => decode_data_processing_reg(hw),
        0b010001 => decode_special_data_branch(hw),
        _ => DecodedInsn::Undefined { halfword: hw },
    }
}

/// Bits [15:10] = 010000: Data processing (register).
///
/// Field layout: `[9:6]=opcode [5:3]=Rm/Rs [2:0]=Rdn/Rn/Rd`
fn decode_data_processing_reg(hw: u16) -> DecodedInsn {
    let opcode = (hw >> 6) & 0x0F; // bits [9:6]
    let rdn = (hw & 0x07) as u8; // bits [2:0]
    let rm = ((hw >> 3) & 0x07) as u8; // bits [5:3]

    match opcode {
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
        _ => DecodedInsn::Undefined { halfword: hw },
    }
}

/// Bits [15:12] = 1011: Miscellaneous 16-bit instructions.
///
/// For Step 3, this decodes sign/zero extend and byte-reverse operations.
/// Other misc instructions (PUSH/POP, CBZ/CBNZ, IT, hints) are deferred.
fn decode_misc_16bit(hw: u16) -> DecodedInsn {
    let rd = (hw & 0x07) as u8;
    let rm = ((hw >> 3) & 0x07) as u8;

    // Extend: bits [15:6] = 10_1100_10xx
    // Reverse: bits [15:6] = 10_1110_10xx
    let top10 = hw >> 6;
    match top10 {
        0b10_1100_1000 => DecodedInsn::Sxth { rd, rm },
        0b10_1100_1001 => DecodedInsn::Sxtb { rd, rm },
        0b10_1100_1010 => DecodedInsn::Uxth { rd, rm },
        0b10_1100_1011 => DecodedInsn::Uxtb { rd, rm },
        0b10_1110_1000 => DecodedInsn::Rev { rd, rm },
        0b10_1110_1001 => DecodedInsn::Rev16 { rd, rm },
        0b10_1110_1011 => DecodedInsn::Revsh { rd, rm },
        _ => DecodedInsn::Undefined { halfword: hw },
    }
}

/// Bits [15:10] = 010001: Special data instructions and branch
fn decode_special_data_branch(hw: u16) -> DecodedInsn {
    let op = (hw >> 8) & 0x03; // bits [9:8]
    // Low 3 bits of Rd (for ADD/MOV) or Rn (for CMP).
    let low3 = (hw & 0x07) as u8; // bits [2:0]
    let rm = ((hw >> 3) & 0x0F) as u8; // bits [6:3] (4-bit, includes high regs)
    // High bit of Rd (ADD/MOV) or Rn (CMP) — called D for ADD/MOV, N for CMP.
    let high_bit = ((hw >> 7) & 0x01) as u8;
    let rdn = (high_bit << 3) | low3;

    match op {
        0b00 => DecodedInsn::AddRegHigh { rd: rdn, rm },
        0b01 => DecodedInsn::CmpRegHigh { rn: rdn, rm },
        0b10 => DecodedInsn::MovRegHigh { rd: rdn, rm },
        // 0b11: BX / BLX — Step 5
        _ => DecodedInsn::Undefined { halfword: hw },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_movs_r0_42() {
        let insn = decode(0x202A, None).unwrap();
        assert_eq!(insn, DecodedInsn::MovsImm8 { rd: 0, imm8: 42 });
        assert_eq!(insn.width(), 2);
    }

    #[test]
    fn decode_movs_r7_255() {
        let insn = decode(0x27FF, None).unwrap();
        assert_eq!(insn, DecodedInsn::MovsImm8 { rd: 7, imm8: 255 });
    }

    #[test]
    fn decode_adds_r0_r1_imm3_1() {
        // ADDS R0, R1, #1 = 0x1C48
        let insn = decode(0x1C48, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::AddImm3 {
                rd: 0,
                rn: 1,
                imm3: 1
            }
        );
    }

    #[test]
    fn decode_adds_r0_r1_r2() {
        // ADDS R0, R1, R2 = 0x1888
        let insn = decode(0x1888, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::AddReg3 {
                rd: 0,
                rn: 1,
                rm: 2
            }
        );
    }

    #[test]
    fn decode_subs_r0_r1_imm3_1() {
        // SUBS R0, R1, #1 = 0x1E48
        let insn = decode(0x1E48, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::SubImm3 {
                rd: 0,
                rn: 1,
                imm3: 1
            }
        );
    }

    #[test]
    fn decode_subs_r0_r1_r2() {
        // SUBS R0, R1, R2 = 0x1A88
        let insn = decode(0x1A88, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::SubReg3 {
                rd: 0,
                rn: 1,
                rm: 2
            }
        );
    }

    #[test]
    fn decode_adds_r0_imm8_100() {
        // ADDS R0, #100 = 0x3064
        let insn = decode(0x3064, None).unwrap();
        assert_eq!(insn, DecodedInsn::AddImm8 { rdn: 0, imm8: 100 });
    }

    #[test]
    fn decode_subs_r0_imm8_50() {
        // SUBS R0, #50 = 0x3832
        let insn = decode(0x3832, None).unwrap();
        assert_eq!(insn, DecodedInsn::SubImm8 { rdn: 0, imm8: 50 });
    }

    #[test]
    fn decode_cmp_r0_imm8_0() {
        // CMP R0, #0 = 0x2800
        let insn = decode(0x2800, None).unwrap();
        assert_eq!(insn, DecodedInsn::CmpImm8 { rn: 0, imm8: 0 });
    }

    #[test]
    fn decode_cmp_r0_r1() {
        // CMP R0, R1 = 0x4288
        let insn = decode(0x4288, None).unwrap();
        assert_eq!(insn, DecodedInsn::CmpReg { rn: 0, rm: 1 });
    }

    #[test]
    fn decode_cmn_r0_r1() {
        // CMN R0, R1 = 0x42C8
        let insn = decode(0x42C8, None).unwrap();
        assert_eq!(insn, DecodedInsn::CmnReg { rn: 0, rm: 1 });
    }

    #[test]
    fn decode_mov_r0_r1() {
        // MOV R0, R1 = 0x4608
        let insn = decode(0x4608, None).unwrap();
        assert_eq!(insn, DecodedInsn::MovRegHigh { rd: 0, rm: 1 });
    }

    #[test]
    fn decode_mov_r8_r3() {
        // MOV R8, R3 = 0x4698
        let insn = decode(0x4698, None).unwrap();
        assert_eq!(insn, DecodedInsn::MovRegHigh { rd: 8, rm: 3 });
    }

    #[test]
    fn decode_add_r0_r8() {
        // ADD R0, R8 = 0x4440
        let insn = decode(0x4440, None).unwrap();
        assert_eq!(insn, DecodedInsn::AddRegHigh { rd: 0, rm: 8 });
    }

    #[test]
    fn decode_cmp_high_reg() {
        // CMP R0, R8 = 0x4540 (op=01, D=0, Rm=1000, Rd_lo=000)
        let insn = decode(0x4540, None).unwrap();
        assert_eq!(insn, DecodedInsn::CmpRegHigh { rn: 0, rm: 8 });
    }

    #[test]
    fn decode_mov_pc_lr() {
        // MOV PC, LR = 0x46F7 (op=10, D=1, Rm=1110, Rd_lo=111) → rd=15, rm=14
        let insn = decode(0x46F7, None).unwrap();
        assert_eq!(insn, DecodedInsn::MovRegHigh { rd: 15, rm: 14 });
    }

    // --- Shift (imm) ---

    #[test]
    fn decode_lsls_r0_r1_imm5() {
        // LSLS R0, R1, #4 = 0x0108
        let insn = decode(0x0108, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::LslImm {
                rd: 0,
                rm: 1,
                imm5: 4
            }
        );
    }

    #[test]
    fn decode_lsrs_r0_r1_imm5() {
        // LSRS R0, R1, #4 = 0x0908
        let insn = decode(0x0908, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::LsrImm {
                rd: 0,
                rm: 1,
                imm5: 4
            }
        );
    }

    #[test]
    fn decode_asrs_r0_r1_imm5() {
        // ASRS R0, R1, #4 = 0x1108
        let insn = decode(0x1108, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::AsrImm {
                rd: 0,
                rm: 1,
                imm5: 4
            }
        );
    }

    // --- Data processing (register) ---

    #[test]
    fn decode_ands_r0_r1() {
        // ANDS R0, R1 = 0x4008
        let insn = decode(0x4008, None).unwrap();
        assert_eq!(insn, DecodedInsn::AndReg { rdn: 0, rm: 1 });
    }

    #[test]
    fn decode_orrs_r0_r1() {
        // ORRS R0, R1 = 0x4308
        let insn = decode(0x4308, None).unwrap();
        assert_eq!(insn, DecodedInsn::OrrReg { rdn: 0, rm: 1 });
    }

    #[test]
    fn decode_muls_r0_r1() {
        // MULS R0, R1 = 0x4348
        let insn = decode(0x4348, None).unwrap();
        assert_eq!(insn, DecodedInsn::MulReg { rdn: 0, rn: 1 });
    }

    #[test]
    fn decode_mvns_r0_r1() {
        // MVNS R0, R1 = 0x43C8
        let insn = decode(0x43C8, None).unwrap();
        assert_eq!(insn, DecodedInsn::MvnReg { rd: 0, rm: 1 });
    }

    #[test]
    fn decode_lsls_reg() {
        // LSLS R0, R1 = 0x4088
        let insn = decode(0x4088, None).unwrap();
        assert_eq!(insn, DecodedInsn::LslReg { rdn: 0, rs: 1 });
    }

    #[test]
    fn decode_rsbs_neg() {
        // RSBS R0, R1, #0 (NEG R0, R1) = 0x4248
        let insn = decode(0x4248, None).unwrap();
        assert_eq!(insn, DecodedInsn::RsbImm { rd: 0, rn: 1 });
    }

    // --- Extend / Reverse ---

    #[test]
    fn decode_sxth() {
        // SXTH R0, R1 = 0xB208
        let insn = decode(0xB208, None).unwrap();
        assert_eq!(insn, DecodedInsn::Sxth { rd: 0, rm: 1 });
    }

    #[test]
    fn decode_uxtb() {
        // UXTB R0, R1 = 0xB2C8
        let insn = decode(0xB2C8, None).unwrap();
        assert_eq!(insn, DecodedInsn::Uxtb { rd: 0, rm: 1 });
    }

    #[test]
    fn decode_rev() {
        // REV R0, R1 = 0xBA08
        let insn = decode(0xBA08, None).unwrap();
        assert_eq!(insn, DecodedInsn::Rev { rd: 0, rm: 1 });
    }

    #[test]
    fn decode_revsh() {
        // REVSH R0, R1 = 0xBAC8
        let insn = decode(0xBAC8, None).unwrap();
        assert_eq!(insn, DecodedInsn::Revsh { rd: 0, rm: 1 });
    }

    #[test]
    fn is_32bit_prefix_examples() {
        assert!(is_32bit_prefix(0xF000));
        assert!(!is_32bit_prefix(0x202A));
        assert!(is_32bit_prefix(0xE800));
        assert!(!is_32bit_prefix(0xE000));
    }

    #[test]
    fn decode_32bit_needs_second_halfword() {
        let result = decode(0xF000, None);
        assert_eq!(result, Err(DecodeError::Need32BitHalfword));
    }
}
