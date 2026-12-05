use crate::decode::{AtomicKind, BranchKind, OpImmKind, OpKind};

pub(crate) fn branch_taken(kind: BranchKind, a: u32, b: u32) -> bool {
    match kind {
        BranchKind::Eq => a == b,
        BranchKind::Ne => a != b,
        BranchKind::Lt => (a as i32) < (b as i32),
        BranchKind::Ge => (a as i32) >= (b as i32),
        BranchKind::Ltu => a < b,
        BranchKind::Geu => a >= b,
    }
}

pub(crate) fn op_imm(kind: OpImmKind, a: u32, imm: u32) -> u32 {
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

pub(crate) fn op(kind: OpKind, sub: u8, a: u32, b: u32) -> u32 {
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
        OpKind::Divu => {
            if b == 0 {
                u32::MAX
            } else {
                a / b
            }
        }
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

pub(crate) fn amo(kind: AtomicKind, v: u32, b: u32) -> u32 {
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
