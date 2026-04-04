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
    // --- Thumb-16: Move ---
    /// MOVS Rd, #imm8  (encoding T1)
    MovsImm8 { rd: u8, imm8: u8 },

    /// Undefined / not yet decoded instruction.
    Undefined { halfword: u16 },
}

impl DecodedInsn {
    /// Instruction width in bytes (2 for 16-bit, 4 for 32-bit).
    pub fn width(&self) -> u32 {
        match self {
            DecodedInsn::MovsImm8 { .. } => 2,
            DecodedInsn::Undefined { .. } => 2,
        }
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
    let op = hw >> 13; // bits [15:13]

    match op {
        0b001 => {
            // Format 3: MOV/CMP/ADD/SUB immediate (bits [15:11] = 001xx)
            let op2 = (hw >> 11) & 0x03; // bits [12:11]
            let rd = ((hw >> 8) & 0x07) as u8; // bits [10:8]
            let imm8 = (hw & 0xFF) as u8;

            match op2 {
                0b00 => DecodedInsn::MovsImm8 { rd, imm8 },
                // CMP, ADD, SUB will be added in Step 2
                _ => DecodedInsn::Undefined { halfword: hw },
            }
        }
        _ => DecodedInsn::Undefined { halfword: hw },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_movs_r0_42() {
        // MOVS R0, #42 = 0x202A
        let insn = decode(0x202A, None).unwrap();
        assert_eq!(insn, DecodedInsn::MovsImm8 { rd: 0, imm8: 42 });
        assert_eq!(insn.width(), 2);
    }

    #[test]
    fn decode_movs_r7_255() {
        // MOVS R7, #255 = 0x27FF
        let insn = decode(0x27FF, None).unwrap();
        assert_eq!(insn, DecodedInsn::MovsImm8 { rd: 7, imm8: 255 });
    }

    #[test]
    fn decode_movs_r3_0() {
        // MOVS R3, #0 = 0x2300
        let insn = decode(0x2300, None).unwrap();
        assert_eq!(insn, DecodedInsn::MovsImm8 { rd: 3, imm8: 0 });
    }

    #[test]
    fn is_32bit_prefix_examples() {
        // BL prefix: 0xF000 = 0b1111_0000_0000_0000
        assert!(is_32bit_prefix(0xF000));
        // 16-bit instruction
        assert!(!is_32bit_prefix(0x202A));
        // Edge: 0xE800 = 0b1110_1... → 32-bit
        assert!(is_32bit_prefix(0xE800));
        // 0xE000 = 0b1110_0... → 16-bit (unconditional branch)
        assert!(!is_32bit_prefix(0xE000));
    }

    #[test]
    fn decode_32bit_needs_second_halfword() {
        let result = decode(0xF000, None);
        assert_eq!(result, Err(DecodeError::Need32BitHalfword));
    }

    #[test]
    fn decode_unknown_16bit_is_undefined() {
        // 0x0000 is LSL R0, R0, #0 — not yet decoded
        let insn = decode(0x0000, None).unwrap();
        assert!(matches!(insn, DecodedInsn::Undefined { .. }));
    }
}
