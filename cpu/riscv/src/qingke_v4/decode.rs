use crate::decode::*;

/// Decode an instruction of the QingKe V4C.
///
/// Xwchc reuses the compressed floating-point and Zcb slots for byte and
/// halfword transfers, which expand to ordinary loads and stores here.
pub fn decode(raw: u32) -> Decoded {
    let stack = raw & 0xf803 == 0x8000;
    if stack || raw & 0x6001 == 0x2000 {
        let reg = (8 + (raw >> 2 & 7)) as u8;
        let (base, store, half, offset, low) = if stack {
            (
                2,
                raw & 64 != 0,
                raw & 32 != 0,
                (raw >> 7) & 14,
                (raw >> 7) & 1,
            )
        } else {
            (
                (8 + (raw >> 7 & 7)) as u8,
                raw & 0x8000 != 0,
                raw & 2 != 0,
                (raw >> 4 & 6) | (raw >> 7 & 24),
                raw >> 12 & 1,
            )
        };
        let imm = offset
            | if half {
                low << if stack { 4 } else { 5 }
            } else {
                low
            };
        let insn = match (store, half) {
            (true, _) => Insn::Store {
                kind: if half {
                    StoreKind::Half
                } else {
                    StoreKind::Byte
                },
                rs1: base,
                rs2: reg,
                imm,
            },
            (false, _) => Insn::Load {
                kind: if half {
                    LoadKind::HalfUnsigned
                } else {
                    LoadKind::ByteUnsigned
                },
                rd: reg,
                rs1: base,
                imm,
            },
        };
        return Decoded { insn, len: 2 };
    }
    // The other Zcb slots are unassigned on this core.
    if raw & 0xe003 == 0x8000 || raw & 0xfc03 == 0x9c01 {
        return Decoded {
            insn: Insn::Illegal,
            len: 2,
        };
    }
    // The reserved operands of FENCE and FENCE.I must be ignored, and neither
    // affects this single hart without an instruction cache.
    if raw & 0x607f == 0x0f {
        return Decoded {
            insn: Insn::Fence,
            len: 4,
        };
    }
    crate::decode::decode(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Registers and immediates of `[c.lbu, c.lhu, c.sb, c.sh]` with every
    /// offset bit in the position the QingKe V4 manual gives it.
    #[test]
    fn byte_and_halfword_transfers() {
        // llvm-mc -triple=riscv32 -mattr=+c,+xwchc -show-encoding
        let cases = [
            (0x3fe0, "lbu", 8, 15, 31),
            (0x3fe2, "lhu", 8, 15, 62),
            (0xbfe0, "sb", 8, 15, 31),
            (0xbfe2, "sh", 8, 15, 62),
        ];
        for (raw, name, reg, base, imm) in cases {
            let insn = match name {
                "lbu" => Insn::Load {
                    kind: LoadKind::ByteUnsigned,
                    rd: reg,
                    rs1: base,
                    imm,
                },
                "lhu" => Insn::Load {
                    kind: LoadKind::HalfUnsigned,
                    rd: reg,
                    rs1: base,
                    imm,
                },
                "sb" => Insn::Store {
                    kind: StoreKind::Byte,
                    rs1: base,
                    rs2: reg,
                    imm,
                },
                _ => Insn::Store {
                    kind: StoreKind::Half,
                    rs1: base,
                    rs2: reg,
                    imm,
                },
            };
            assert_eq!(decode(raw), Decoded { insn, len: 2 }, "{raw:#x}");
        }
    }

    /// Outside the slots Xwchc and Zcb use, the decoder is the shared one.
    #[test]
    fn other_compressed_instructions_are_shared() {
        for raw in (0..=0xffffu32).filter(|raw| raw & 3 != 3) {
            let special =
                raw & 0x6001 == 0x2000 || raw & 0xe003 == 0x8000 || raw & 0xfc03 == 0x9c01;
            if !special {
                assert_eq!(decode(raw), crate::decode::decode(raw), "{raw:#x}");
            } else if raw & 0x6001 == 0x2000 || raw & 0xf803 == 0x8000 {
                assert!(matches!(
                    decode(raw).insn,
                    Insn::Load { .. } | Insn::Store { .. }
                ));
            } else {
                assert_eq!(decode(raw).insn, Insn::Illegal, "{raw:#x}");
            }
        }
    }
}
