use crate::decode::{AtomicKind, BitKind, BranchKind, Insn, OpImmKind, OpKind};

pub(crate) fn bitop(kind: BitKind, a: u32, b: u32, width: u8) -> u32 {
    use BitKind::*;
    let sh = b & 31;
    match kind {
        Sh1add => (a << 1).wrapping_add(b),
        Sh2add => (a << 2).wrapping_add(b),
        Sh3add => (a << 3).wrapping_add(b),
        Andn => a & !b,
        Orn => a | !b,
        Xnor => !(a ^ b),
        Clz => a.leading_zeros(),
        Ctz => a.trailing_zeros(),
        Cpop => a.count_ones(),
        Max => {
            if (a as i32) > (b as i32) {
                a
            } else {
                b
            }
        }
        Maxu => a.max(b),
        Min => {
            if (a as i32) < (b as i32) {
                a
            } else {
                b
            }
        }
        Minu => a.min(b),
        SextB => a as i8 as i32 as u32,
        SextH => a as i16 as i32 as u32,
        ZextH => a & 0xffff,
        Rol => a.rotate_left(sh),
        Ror => a.rotate_right(sh),
        OrcB => (0..4).fold(0, |out, i| {
            out | if (a >> (i * 8)) & 255 != 0 {
                255 << (i * 8)
            } else {
                0
            }
        }),
        Rev8 => a.swap_bytes(),
        Bclr => a & !(1 << sh),
        Bext => (a >> sh) & 1,
        Binv => a ^ (1 << sh),
        Bset => a | (1 << sh),
        Pack => (a & 0xffff) | (b << 16),
        Packh => (a & 0xff) | ((b & 0xff) << 8),
        Brev8 => (0..4).fold(0, |out, i| {
            out | (((a >> (i * 8)) as u8).reverse_bits() as u32) << (i * 8)
        }),
        Zip => (0..16).fold(0, |out, i| {
            out | (((a >> i) & 1) << (2 * i)) | (((a >> (i + 16)) & 1) << (2 * i + 1))
        }),
        Unzip => (0..16).fold(0, |out, i| {
            out | (((a >> (2 * i)) & 1) << i) | (((a >> (2 * i + 1)) & 1) << (i + 16))
        }),
        Bextm => (a >> sh) & ((1u32 << width) - 1),
    }
}

pub fn branch_taken(kind: BranchKind, a: u32, b: u32) -> bool {
    match kind {
        BranchKind::Eq => a == b,
        BranchKind::Ne => a != b,
        BranchKind::Lt => (a as i32) < (b as i32),
        BranchKind::Ge => (a as i32) >= (b as i32),
        BranchKind::Ltu => a < b,
        BranchKind::Geu => a >= b,
    }
}

pub fn op_imm(kind: OpImmKind, a: u32, imm: u32) -> u32 {
    let sh = imm & 31;
    match kind {
        OpImmKind::Add => a.wrapping_add(imm),
        OpImmKind::ShiftLeft => a << sh,
        OpImmKind::SetLess => u32::from((a as i32) < (imm as i32)),
        OpImmKind::SetLessUnsigned => u32::from(a < imm),
        OpImmKind::Xor => a ^ imm,
        OpImmKind::ShiftRight => {
            if imm & 0x400 != 0 {
                ((a as i32) >> sh) as u32
            } else {
                a >> sh
            }
        }
        OpImmKind::Or => a | imm,
        OpImmKind::And => a & imm,
    }
}

pub fn op(kind: OpKind, sub: u8, a: u32, b: u32) -> u32 {
    let sh = b & 31;
    match kind {
        OpKind::Mul => a.wrapping_mul(b),
        OpKind::Mulh => ((a as i32 as i64 * b as i32 as i64) >> 32) as u32,
        OpKind::Mulhsu => ((a as i32 as i64 * b as u64 as i64) >> 32) as u32,
        OpKind::Mulhu => ((a as u64 * b as u64) >> 32) as u32,
        OpKind::Div => {
            if b == 0 {
                u32::MAX
            } else {
                (a as i32).checked_div(b as i32).unwrap_or(i32::MIN) as u32
            }
        }
        OpKind::Divu => a.checked_div(b).unwrap_or(u32::MAX),
        OpKind::Rem => {
            if b == 0 {
                a
            } else {
                (a as i32).checked_rem(b as i32).unwrap_or(0) as u32
            }
        }
        OpKind::Remu => {
            if b == 0 {
                a
            } else {
                a % b
            }
        }
        OpKind::Add => {
            if sub == 0x20 {
                a.wrapping_sub(b)
            } else {
                a.wrapping_add(b)
            }
        }
        OpKind::ShiftLeft => a << sh,
        OpKind::SetLess => u32::from((a as i32) < (b as i32)),
        OpKind::SetLessUnsigned => u32::from(a < b),
        OpKind::Xor => a ^ b,
        OpKind::ShiftRight => {
            if sub == 0x20 {
                ((a as i32) >> sh) as u32
            } else {
                a >> sh
            }
        }
        OpKind::Or => a | b,
        OpKind::And => a & b,
    }
}

pub fn amo(kind: AtomicKind, v: u32, b: u32) -> u32 {
    match kind {
        AtomicKind::Add => v.wrapping_add(b),
        AtomicKind::Swap => b,
        AtomicKind::Xor => v ^ b,
        AtomicKind::Or => v | b,
        AtomicKind::And => v & b,
        AtomicKind::Min => {
            if (v as i32) < (b as i32) {
                v
            } else {
                b
            }
        }
        AtomicKind::Max => {
            if (v as i32) > (b as i32) {
                v
            } else {
                b
            }
        }
        AtomicKind::MinUnsigned => v.min(b),
        AtomicKind::MaxUnsigned => v.max(b),
        AtomicKind::Lr | AtomicKind::Sc => unreachable!("handled above"),
    }
}

/// Execute an instruction that only touches the integer registers and return
/// the next PC, or `None` for any other instruction.
#[inline(always)]
pub(crate) fn register_op(x: &mut [u32; 32], pc: u32, insn: Insn, mut next: u32) -> Option<u32> {
    // Each arm writes its own result: joining them costs the batched loops 2 %.
    match insn {
        Insn::Lui { rd, imm } => write(x, rd, imm),
        Insn::Auipc { rd, imm } => write(x, rd, pc.wrapping_add(imm)),
        Insn::Jal { rd, imm } => {
            write(x, rd, next);
            next = pc.wrapping_add(imm);
        }
        Insn::Jalr { rd, rs1, imm } => {
            let target = x[rs1 as usize].wrapping_add(imm) & !1;
            write(x, rd, next);
            next = target;
        }
        Insn::Branch {
            kind,
            rs1,
            rs2,
            imm,
        } => {
            if branch_taken(kind, x[rs1 as usize], x[rs2 as usize]) {
                next = pc.wrapping_add(imm)
            }
        }
        Insn::OpImm { kind, rd, rs1, imm } => write(x, rd, op_imm(kind, x[rs1 as usize], imm)),
        Insn::Op {
            kind,
            rd,
            rs1,
            rs2,
            sub,
        } => write(x, rd, op(kind, sub, x[rs1 as usize], x[rs2 as usize])),
        _ => return None,
    }
    Some(next)
}

#[inline(always)]
fn write(x: &mut [u32; 32], rd: u8, value: u32) {
    if rd != 0 {
        x[rd as usize] = value;
    }
}
