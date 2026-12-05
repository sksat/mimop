//! Pure RV32IMAC instruction decoder. Compressed instructions expand to the
//! same operations as their 32-bit equivalents.

macro_rules! kind_enum {
    ($name:ident { $($variant:ident = $value:literal),+ $(,)? }) => {
        #[repr(u8)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($variant = $value),+ }
        impl From<u8> for $name {
            fn from(value: u8) -> Self {
                match value { $($value => Self::$variant,)+ _ => unreachable!("validated instruction kind") }
            }
        }
    };
}
kind_enum!(BranchKind { Eq=0, Ne=1, Lt=4, Ge=5, Ltu=6, Geu=7 });
kind_enum!(LoadKind { Byte=0, Half=1, Word=2, ByteUnsigned=4, HalfUnsigned=5 });
kind_enum!(StoreKind { Byte=0, Half=1, Word=2 });
kind_enum!(OpImmKind { Add=0, ShiftLeft=1, SetLess=2, SetLessUnsigned=3, Xor=4, ShiftRight=5, Or=6, And=7 });
kind_enum!(OpKind { Add=0, ShiftLeft=1, SetLess=2, SetLessUnsigned=3, Xor=4, ShiftRight=5, Or=6, And=7,
    Mul=8, Mulh=9, Mulhsu=10, Mulhu=11, Div=12, Divu=13, Rem=14, Remu=15 });
kind_enum!(AtomicKind { Add=0, Swap=1, Lr=2, Sc=3, Xor=4, Or=8, And=12, Min=16, Max=20, MinUnsigned=24, MaxUnsigned=28 });
kind_enum!(CsrKind { Write=1, Set=2, Clear=3, WriteImmediate=5, SetImmediate=6, ClearImmediate=7 });
kind_enum!(BitKind { Sh1add=0, Sh2add=1, Sh3add=2, Andn=3, Orn=4, Xnor=5,
    Clz=6, Ctz=7, Cpop=8, Max=9, Maxu=10, Min=11, Minu=12, SextB=13,
    SextH=14, ZextH=15, Rol=16, Ror=17, OrcB=18, Rev8=19,
    Bclr=20, Bext=21, Binv=22, Bset=23, Pack=24, Packh=25,
    Brev8=26, Zip=27, Unzip=28, Bextm=29 });

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Insn {
    Illegal,
    Bit {
        kind: BitKind,
        rd: u8,
        rs1: u8,
        rs2: u8,
        imm: u8,
        immediate: bool,
        width: u8,
    },
    ZcmpStack {
        mode: u8,
        rlist: u8,
        spimm: u8,
    },
    ZcmpMove {
        to_saved: bool,
        r1: u8,
        r2: u8,
    },
    Lui {
        rd: u8,
        imm: u32,
    },
    Auipc {
        rd: u8,
        imm: u32,
    },
    Jal {
        rd: u8,
        imm: u32,
    },
    Jalr {
        rd: u8,
        rs1: u8,
        imm: u32,
    },
    Branch {
        kind: BranchKind,
        rs1: u8,
        rs2: u8,
        imm: u32,
    },
    Load {
        kind: LoadKind,
        rd: u8,
        rs1: u8,
        imm: u32,
    },
    Store {
        kind: StoreKind,
        rs1: u8,
        rs2: u8,
        imm: u32,
    },
    OpImm {
        kind: OpImmKind,
        rd: u8,
        rs1: u8,
        imm: u32,
    },
    Op {
        kind: OpKind,
        rd: u8,
        rs1: u8,
        rs2: u8,
        sub: u8,
    },
    Atomic {
        kind: AtomicKind,
        rd: u8,
        rs1: u8,
        rs2: u8,
    },
    Csr {
        kind: CsrKind,
        rd: u8,
        rs1: u8,
        addr: u16,
    },
    Fence,
    FenceI,
    Ecall,
    Ebreak,
    Mret,
    Wfi,
    Block,
    Unblock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decoded {
    pub insn: Insn,
    pub len: u8,
}

fn sext(value: u32, bits: u32) -> u32 {
    ((value << (32 - bits)) as i32 >> (32 - bits)) as u32
}
fn rd(w: u32) -> u8 {
    ((w >> 7) & 31) as u8
}
fn rs1(w: u32) -> u8 {
    ((w >> 15) & 31) as u8
}
fn rs2(w: u32) -> u8 {
    ((w >> 20) & 31) as u8
}
fn funct(w: u32) -> u8 {
    ((w >> 12) & 7) as u8
}

fn bit_insn(w: u32, d: u8, a: u8, b: u8, f: u8) -> Insn {
    use BitKind::*;
    let sub = (w >> 25) as u8;
    let opcode = w & 0x7f;
    let immediate = opcode == 0x13 || (opcode == 0x0b && f == 4);
    let kind = match (opcode, sub, f, b) {
        (0x33, 0x10, 2, _) => Sh1add,
        (0x33, 0x10, 4, _) => Sh2add,
        (0x33, 0x10, 6, _) => Sh3add,
        (0x33, 0x20, 7, _) => Andn,
        (0x33, 0x20, 6, _) => Orn,
        (0x33, 0x20, 4, _) => Xnor,
        (0x33, 0x05, 6, _) => Max,
        (0x33, 0x05, 7, _) => Maxu,
        (0x33, 0x05, 4, _) => Min,
        (0x33, 0x05, 5, _) => Minu,
        (0x33, 0x30, 1, _) => Rol,
        (0x33, 0x30, 5, _) => Ror,
        (0x33, 0x24, 1, _) | (0x13, 0x24, 1, _) => Bclr,
        (0x33, 0x24, 5, _) | (0x13, 0x24, 5, _) => Bext,
        (0x33, 0x34, 1, _) | (0x13, 0x34, 1, _) => Binv,
        (0x33, 0x14, 1, _) | (0x13, 0x14, 1, _) => Bset,
        (0x33, 0x04, 4, 0) => ZextH,
        (0x33, 0x04, 4, _) => Pack,
        (0x33, 0x04, 7, _) => Packh,
        (0x13, 0x30, 5, _) => Ror,
        (0x13, 0x30, 1, 0) => Clz,
        (0x13, 0x30, 1, 1) => Ctz,
        (0x13, 0x30, 1, 2) => Cpop,
        (0x13, 0x30, 1, 4) => SextB,
        (0x13, 0x30, 1, 5) => SextH,
        (0x13, 0x14, 5, 7) => OrcB,
        (0x13, 0x34, 5, 24) => Rev8,
        (0x13, 0x34, 5, 7) => Brev8,
        (0x13, 0x04, 1, 15) => Zip,
        (0x13, 0x04, 5, 15) => Unzip,
        (0x0b, _, 0 | 4, _) if w >> 29 == 0 && w & (1 << 25) == 0 => Bextm,
        _ => return Insn::Illegal,
    };
    Insn::Bit {
        kind,
        rd: d,
        rs1: a,
        rs2: b,
        imm: b,
        immediate,
        width: if kind == Bextm {
            ((w >> 26) & 7) as u8 + 1
        } else {
            0
        },
    }
}

pub fn decode(raw: u32) -> Decoded {
    if raw & 3 != 3 {
        return decode16(raw as u16);
    }
    let w = raw;
    let d = rd(w);
    let a = rs1(w);
    let b = rs2(w);
    let f = funct(w);
    let imm_i = sext(w >> 20, 12);
    let insn = match w & 0x7f {
        0x37 => Insn::Lui {
            rd: d,
            imm: w & 0xfffff000,
        },
        0x17 => Insn::Auipc {
            rd: d,
            imm: w & 0xfffff000,
        },
        0x6f => {
            let v = ((w >> 31) << 20)
                | (((w >> 12) & 255) << 12)
                | (((w >> 20) & 1) << 11)
                | (((w >> 21) & 1023) << 1);
            Insn::Jal {
                rd: d,
                imm: sext(v, 21),
            }
        }
        0x67 if f == 0 => Insn::Jalr {
            rd: d,
            rs1: a,
            imm: imm_i,
        },
        0x63 if matches!(f, 0 | 1 | 4 | 5 | 6 | 7) => {
            let v = ((w >> 31) << 12)
                | (((w >> 7) & 1) << 11)
                | (((w >> 25) & 63) << 5)
                | (((w >> 8) & 15) << 1);
            Insn::Branch {
                kind: (f).into(),
                rs1: a,
                rs2: b,
                imm: sext(v, 13),
            }
        }
        0x03 if matches!(f, 0 | 1 | 2 | 4 | 5) => Insn::Load {
            kind: (f).into(),
            rd: d,
            rs1: a,
            imm: imm_i,
        },
        0x23 if matches!(f, 0..=2) => Insn::Store {
            kind: (f).into(),
            rs1: a,
            rs2: b,
            imm: sext(((w >> 25) << 5) | ((w >> 7) & 31), 12),
        },
        0x13 if f == 1 || f == 5 => {
            let bit = bit_insn(w, d, a, b, f);
            if bit != Insn::Illegal {
                bit
            } else if (f == 1 && w >> 25 == 0) || (f == 5 && matches!(w >> 25, 0 | 0x20)) {
                Insn::OpImm {
                    kind: f.into(),
                    rd: d,
                    rs1: a,
                    imm: (w >> 20) & 0xfff,
                }
            } else {
                Insn::Illegal
            }
        }
        0x13 if matches!(f, 0 | 2 | 3 | 4 | 6 | 7)
            || (f == 1 && w >> 25 == 0)
            || (f == 5 && matches!(w >> 25, 0 | 0x20)) =>
        {
            Insn::OpImm {
                kind: (f).into(),
                rd: d,
                rs1: a,
                imm: if f == 1 || f == 5 {
                    (w >> 20) & 0xfff
                } else {
                    imm_i
                },
            }
        }
        0x33 if w == 0x0000_2033 => Insn::Block,
        0x33 if w == 0x0010_2033 => Insn::Unblock,
        0x33 if (w >> 25 == 0 && matches!(f, 0..=7))
            || (w >> 25 == 0x20 && matches!(f, 0 | 5))
            || (w >> 25 == 1) =>
        {
            Insn::Op {
                kind: (if w >> 25 == 1 { f + 8 } else { f }).into(),
                rd: d,
                rs1: a,
                rs2: b,
                sub: (w >> 25) as u8,
            }
        }
        0x33 | 0x0b => bit_insn(w, d, a, b, f),
        0x2f if f == 2
            && matches!(
                (w >> 27) & 31,
                0 | 1 | 2 | 3 | 4 | 8 | 12 | 16 | 20 | 24 | 28
            )
            && ((w >> 27) & 31 != 2 || b == 0) =>
        {
            Insn::Atomic {
                kind: ((w >> 27) as u8 & 31).into(),
                rd: d,
                rs1: a,
                rs2: b,
            }
        }
        0x0f if f == 0 && a == 0 && d == 0 => Insn::Fence,
        0x0f if w == 0x0000_100f => Insn::FenceI,
        0x73 if matches!(f, 1 | 2 | 3 | 5 | 6 | 7) => Insn::Csr {
            kind: (f).into(),
            rd: d,
            rs1: a,
            addr: (w >> 20) as u16,
        },
        0x73 => match w {
            0x00000073 => Insn::Ecall,
            0x00100073 => Insn::Ebreak,
            0x30200073 => Insn::Mret,
            0x10500073 => Insn::Wfi,
            _ => Insn::Illegal,
        },
        _ => Insn::Illegal,
    };
    Decoded { insn, len: 4 }
}

fn decode16(h: u16) -> Decoded {
    let c = h as u32;
    let f = (c >> 13) & 7;
    let q = c & 3;
    let rdp = 8 + ((c >> 2) & 7) as u8;
    let a = 8 + ((c >> 7) & 7) as u8;
    let b = 8 + ((c >> 2) & 7) as u8;
    let rd = ((c >> 7) & 31) as u8;
    let rs2 = ((c >> 2) & 31) as u8;
    let ci = sext(((c >> 2) & 31) | (((c >> 12) & 1) << 5), 6);
    let cj = sext(
        (((c >> 12) & 1) << 11)
            | (((c >> 11) & 1) << 4)
            | (((c >> 9) & 3) << 8)
            | (((c >> 8) & 1) << 10)
            | (((c >> 7) & 1) << 6)
            | (((c >> 6) & 1) << 7)
            | (((c >> 3) & 7) << 1)
            | (((c >> 2) & 1) << 5),
        12,
    );
    let cb = sext(
        (((c >> 12) & 1) << 8)
            | (((c >> 10) & 3) << 3)
            | (((c >> 5) & 3) << 6)
            | (((c >> 3) & 3) << 1)
            | (((c >> 2) & 1) << 5),
        9,
    );
    let zcb = match c & 0xfc03 {
        0x8000 => Some(Insn::Load {
            kind: LoadKind::ByteUnsigned,
            rd: b,
            rs1: a,
            imm: ((c >> 5) & 1) << 1 | ((c >> 6) & 1),
        }),
        0x8400 if c & 0x40 == 0 => Some(Insn::Load {
            kind: LoadKind::HalfUnsigned,
            rd: b,
            rs1: a,
            imm: ((c >> 5) & 1) << 1,
        }),
        0x8400 => Some(Insn::Load {
            kind: LoadKind::Half,
            rd: b,
            rs1: a,
            imm: ((c >> 5) & 1) << 1,
        }),
        0x8800 => Some(Insn::Store {
            kind: StoreKind::Byte,
            rs1: a,
            rs2: b,
            imm: ((c >> 5) & 1) << 1 | ((c >> 6) & 1),
        }),
        0x8c00 if c & 0x40 == 0 => Some(Insn::Store {
            kind: StoreKind::Half,
            rs1: a,
            rs2: b,
            imm: ((c >> 5) & 1) << 1,
        }),
        _ => None,
    };
    let zcb = zcb
        .or_else(|| {
            let word = match c & 0xfc7f {
                0x9c61 => 0x0ff0_7013 | ((a as u32) << 7) | ((a as u32) << 15),
                0x9c65 => 0x6040_1013 | ((a as u32) << 7) | ((a as u32) << 15),
                0x9c69 => 0x0800_4033 | ((a as u32) << 7) | ((a as u32) << 15),
                0x9c6d => 0x6050_1013 | ((a as u32) << 7) | ((a as u32) << 15),
                0x9c75 => 0xfff0_4013 | ((a as u32) << 7) | ((a as u32) << 15),
                _ => return None,
            };
            Some(decode(word).insn)
        })
        .or({
            if c & 0xfc63 == 0x9c41 {
                Some(Insn::Op {
                    kind: OpKind::Mul,
                    rd: a,
                    rs1: a,
                    rs2: b,
                    sub: 1,
                })
            } else {
                None
            }
        });
    let zcmp = match c & 0xff03 {
        0xb802 | 0xba02 | 0xbc02 | 0xbe02 => {
            let rlist = ((c >> 4) & 15) as u8;
            if rlist < 4 {
                Some(Insn::Illegal)
            } else {
                Some(Insn::ZcmpStack {
                    mode: ((c >> 9) & 3) as u8,
                    rlist,
                    spimm: ((c >> 2) & 3) as u8,
                })
            }
        }
        _ => match c & 0xfc63 {
            0xac22 | 0xac62 => {
                let r1 = ((c >> 7) & 7) as u8;
                let r2 = ((c >> 2) & 7) as u8;
                if r1 == r2 {
                    Some(Insn::Illegal)
                } else {
                    Some(Insn::ZcmpMove {
                        to_saved: c & 0x40 == 0,
                        r1,
                        r2,
                    })
                }
            }
            _ => None,
        },
    };
    if let Some(insn) = zcb.or(zcmp) {
        return Decoded { insn, len: 2 };
    }
    let insn = match (q, f) {
        (0, 0) => {
            let imm = (((c >> 7) & 15) << 6)
                | (((c >> 11) & 3) << 4)
                | (((c >> 5) & 1) << 3)
                | (((c >> 6) & 1) << 2);
            if imm == 0 {
                Insn::Illegal
            } else {
                Insn::OpImm {
                    kind: (0).into(),
                    rd: rdp,
                    rs1: 2,
                    imm,
                }
            }
        }
        (0, 2) => Insn::Load {
            kind: (2).into(),
            rd: rdp,
            rs1: a,
            imm: (((c >> 5) & 1) << 6) | (((c >> 10) & 7) << 3) | (((c >> 6) & 1) << 2),
        },
        (0, 6) => Insn::Store {
            kind: (2).into(),
            rs1: a,
            rs2: b,
            imm: (((c >> 5) & 1) << 6) | (((c >> 10) & 7) << 3) | (((c >> 6) & 1) << 2),
        },
        (1, 0) => Insn::OpImm {
            kind: (0).into(),
            rd,
            rs1: rd,
            imm: ci,
        },
        (1, 1) => Insn::Jal { rd: 1, imm: cj },
        (1, 2) => Insn::OpImm {
            kind: (0).into(),
            rd,
            rs1: 0,
            imm: ci,
        },
        (1, 3) if rd == 2 => {
            let v = (((c >> 12) & 1) << 9)
                | (((c >> 6) & 1) << 4)
                | (((c >> 5) & 1) << 6)
                | (((c >> 3) & 3) << 7)
                | (((c >> 2) & 1) << 5);
            if v == 0 {
                Insn::Illegal
            } else {
                Insn::OpImm {
                    kind: (0).into(),
                    rd: 2,
                    rs1: 2,
                    imm: sext(v, 10),
                }
            }
        }
        (1, 3) if ci != 0 => Insn::Lui { rd, imm: ci << 12 },
        (1, 4) => {
            let sub = (c >> 10) & 3;
            match sub {
                0 | 1 => {
                    if c & 0x1000 == 0 {
                        Insn::OpImm {
                            kind: (5).into(),
                            rd: a,
                            rs1: a,
                            imm: ((if sub == 1 { 0x20 } else { 0 }) << 5) | ((c >> 2) & 31),
                        }
                    } else {
                        Insn::Illegal
                    }
                }
                2 => Insn::OpImm {
                    kind: (7).into(),
                    rd: a,
                    rs1: a,
                    imm: ci,
                },
                _ => {
                    if c & 0x1000 != 0 {
                        Insn::Illegal
                    } else {
                        match (c >> 5) & 3 {
                            0 => Insn::Op {
                                kind: (0).into(),
                                rd: a,
                                rs1: a,
                                rs2: b,
                                sub: 0x20,
                            },
                            1 => Insn::Op {
                                kind: (4).into(),
                                rd: a,
                                rs1: a,
                                rs2: b,
                                sub: 0,
                            },
                            2 => Insn::Op {
                                kind: (6).into(),
                                rd: a,
                                rs1: a,
                                rs2: b,
                                sub: 0,
                            },
                            _ => Insn::Op {
                                kind: (7).into(),
                                rd: a,
                                rs1: a,
                                rs2: b,
                                sub: 0,
                            },
                        }
                    }
                }
            }
        }
        (1, 5) => Insn::Jal { rd: 0, imm: cj },
        (1, 6) => Insn::Branch {
            kind: (0).into(),
            rs1: a,
            rs2: 0,
            imm: cb,
        },
        (1, 7) => Insn::Branch {
            kind: (1).into(),
            rs1: a,
            rs2: 0,
            imm: cb,
        },
        (2, 0) if c & 0x1000 == 0 => Insn::OpImm {
            kind: (1).into(),
            rd,
            rs1: rd,
            imm: (c >> 2) & 31,
        },
        (2, 2) if rd != 0 => Insn::Load {
            kind: (2).into(),
            rd,
            rs1: 2,
            imm: (((c >> 2) & 3) << 6) | (((c >> 12) & 1) << 5) | (((c >> 4) & 7) << 2),
        },
        (2, 4) if c & 0x1000 == 0 && rs2 == 0 && rd != 0 => Insn::Jalr {
            rd: 0,
            rs1: rd,
            imm: 0,
        },
        (2, 4) if c & 0x1000 == 0 && rs2 != 0 => Insn::Op {
            kind: (0).into(),
            rd,
            rs1: 0,
            rs2,
            sub: 0,
        },
        (2, 4) if c & 0x1000 != 0 && rs2 == 0 && rd == 0 => Insn::Ebreak,
        (2, 4) if c & 0x1000 != 0 && rs2 == 0 => Insn::Jalr {
            rd: 1,
            rs1: rd,
            imm: 0,
        },
        (2, 4) if c & 0x1000 != 0 => Insn::Op {
            kind: (0).into(),
            rd,
            rs1: rd,
            rs2,
            sub: 0,
        },
        (2, 6) => Insn::Store {
            kind: (2).into(),
            rs1: 2,
            rs2,
            imm: (((c >> 7) & 3) << 6) | (((c >> 9) & 15) << 2),
        },
        _ => Insn::Illegal,
    };
    Decoded { insn, len: 2 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    proptest! { #[test] fn total(raw in any::<u32>()) { let _ = decode(raw); } }
    #[test]
    fn compressed_examples() {
        assert_eq!(
            decode(0x0001).insn,
            Insn::OpImm {
                kind: 0u8.into(),
                rd: 0,
                rs1: 0,
                imm: 0
            }
        );
        assert_eq!(decode(0x9002).insn, Insn::Ebreak);
        assert_eq!(decode(0).insn, Insn::Illegal);
    }
    #[test]
    fn rtl_compressed_hints_and_reserved() {
        for h in [
            0x0001, 0x0005, 0x4005, 0x6005, 0x0002, 0x8006, 0x9006, 0x8001, 0x8401,
        ] {
            assert_ne!(decode(h).insn, Insn::Illegal, "hint {h:#06x}");
        }
        for h in [0x0000, 0x6001, 0x6101, 0x1002, 0x4002] {
            assert_eq!(decode(h).insn, Insn::Illegal, "reserved {h:#06x}");
        }
    }
    #[test]
    fn fence_opcode_matches_rtl_patterns() {
        assert_eq!(decode(0x0000_000f).insn, Insn::Fence);
        assert_eq!(decode(0xfff0_000f).insn, Insn::Fence);
        assert_eq!(decode(0x0000_100f).insn, Insn::FenceI);
        for w in [0x0000_808f, 0x0000_008f, 0x0010_100f, 0x0000_108f] {
            assert_eq!(decode(w).insn, Insn::Illegal, "{w:#010x}");
        }
    }
    #[test]
    fn bitmanip_reserved_encodings() {
        for w in [
            0x0a151633, 0x28b54633, 0x62051513, 0x02051513, 0x24051513, 0x2005050b, 0x0205050b,
        ] {
            assert_eq!(decode(w).insn, Insn::Illegal, "{w:#010x}");
        }
    }
    #[test]
    fn compact_decoded_cache_entry() {
        assert_eq!(std::mem::size_of::<Decoded>(), 12);
    }
}
