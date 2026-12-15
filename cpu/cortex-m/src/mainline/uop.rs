//! Infallible operations for complete, unpredicated integer blocks.
//! FAST admission excludes SP/PC destinations. SP sources read the active
//! bank directly. PC sources must be folded here or stay on the ordinary path.

use super::MainlineProfile;
use super::decode::{
    DataProcOp as D, DecodedInsn, ExtendOp, ImmShift, LongMulOp, MulOp, ReverseOp, ShiftType,
    thumb_expand_imm_c,
};
use super::execute::{
    add_with_carry, apply_imm_shift_c, asr_c, bitfield_mask, eval_condition, lsl_c, lsr_c, ror_c,
};
use super::state::Registers;

// A block has at most one external direct target. Zero is the back edge,
// and the index just past the body is the (distinct) fallthrough.
pub(super) const EXIT: u8 = u8::MAX;

#[derive(Clone, Copy)]
pub(super) enum LogicFlags {
    None,
    KeepCarry,
    Carry(bool),
}

#[derive(Clone, Copy)]
pub(super) enum Uop {
    Nop,
    Jump(u8),
    Cond(u8, u8),
    CompareZero(u8, bool, u8),
    Link(u32, u8),
    MovTop(u8, u32),
    MovI(u8, LogicFlags, u32),
    Mov(u8, u8, ImmShift, bool),
    Mvn(u8, u8, ImmShift, bool),
    AndI(u8, u8, LogicFlags, u32),
    OrrI(u8, u8, LogicFlags, u32),
    EorI(u8, u8, LogicFlags, u32),
    And(u8, u8, u8, ImmShift, bool),
    Bic(u8, u8, u8, ImmShift, bool),
    Orr(u8, u8, u8, ImmShift, bool),
    Orn(u8, u8, u8, ImmShift, bool),
    Eor(u8, u8, u8, ImmShift, bool),
    Tst(u8, u8),
    CmpI(u8, u32),
    Cmp(u8, u8),
    Cmn(u8, u8),
    AddI(u8, u8, bool, u32),
    SubI(u8, u8, bool, u32),
    AdcI(u8, u8, bool, u32),
    RsbI(u8, u8, bool, u32),
    Add(u8, u8, u8, ImmShift, bool),
    Sub(u8, u8, u8, ImmShift, bool),
    Adc(u8, u8, u8, ImmShift, bool),
    Sbc(u8, u8, u8, ImmShift, bool),
    Rsb(u8, u8, u8, ImmShift, bool),
    Lsl(u8, u8, u8, bool),
    Lsr(u8, u8, u8, bool),
    Asr(u8, u8, u8, bool),
    Ror(u8, u8, u8, bool),
    Mul(u8, u8, u8, bool),
    Mla(u8, u8, u8, u8),
    Mls(u8, u8, u8, u8),
    Umull(u8, u8, u8, u8),
    Smull(u8, u8, u8, u8),
    Umlal(u8, u8, u8, u8),
    Smlal(u8, u8, u8, u8),
    Umaal(u8, u8, u8, u8),
    Sxtb(u8, Option<u8>, u8, u8),
    Sxth(u8, Option<u8>, u8, u8),
    Uxtb(u8, Option<u8>, u8, u8),
    Uxth(u8, Option<u8>, u8, u8),
    Rev(u8, u8),
    Rev16(u8, u8),
    Revsh(u8, u8),
    Clz(u8, u8),
    Rbit(u8, u8),
    Insert(u8, u8, u8, u32),
    Extract(u8, u8, u8, u32),
    SignedExtract(u8, u8, u8, u8),
}

pub(super) fn lower(insn: &DecodedInsn, addr: u32, width: u8, dest: u8) -> Option<Uop> {
    use DecodedInsn::*;
    const PLAIN: ImmShift = ImmShift::None;
    use Uop as U;

    Some(match *insn {
        Nop => U::Nop,
        BranchCond { cond, .. } | BranchCondWide { cond, .. } => U::Cond(cond, dest),
        BranchUncond { .. } | BranchUncondWide { .. } => U::Jump(dest),
        Cbz { rn, .. } => U::CompareZero(rn, true, dest),
        Cbnz { rn, .. } => U::CompareZero(rn, false, dest),
        Bl { .. } => U::Link(addr.wrapping_add(width.into()) | 1, dest),

        MovsImm8 { rd, imm8 } => U::MovI(rd, LogicFlags::KeepCarry, imm8.into()),
        MovRegHigh { rd, rm } if rm != 15 => U::Mov(rd, rm, PLAIN, false),
        AddRegHigh { rd, rm } if rm != 15 => U::Add(rd, rd, rm, PLAIN, false),
        CmpRegHigh { rn, rm } if rn != 15 && rm != 15 => U::Cmp(rn, rm),
        AddReg3 { rd, rn, rm } => U::Add(rd, rn, rm, PLAIN, true),
        SubReg3 { rd, rn, rm } => U::Sub(rd, rn, rm, PLAIN, true),
        AddImm3 { rd, rn, imm3 } => U::AddI(rd, rn, true, imm3.into()),
        SubImm3 { rd, rn, imm3 } => U::SubI(rd, rn, true, imm3.into()),
        AddImm8 { rdn, imm8 } => U::AddI(rdn, rdn, true, imm8.into()),
        SubImm8 { rdn, imm8 } => U::SubI(rdn, rdn, true, imm8.into()),
        CmpImm8 { rn, imm8 } => U::CmpI(rn, imm8.into()),
        CmpReg { rn, rm } => U::Cmp(rn, rm),
        CmnReg { rn, rm } => U::Cmn(rn, rm),
        TstReg { rn, rm } => U::Tst(rn, rm),
        AndReg { rdn, rm } => U::And(rdn, rdn, rm, PLAIN, true),
        EorReg { rdn, rm } => U::Eor(rdn, rdn, rm, PLAIN, true),
        OrrReg { rdn, rm } => U::Orr(rdn, rdn, rm, PLAIN, true),
        BicReg { rdn, rm } => U::Bic(rdn, rdn, rm, PLAIN, true),
        MvnReg { rd, rm } => U::Mvn(rd, rm, PLAIN, true),
        AdcReg { rdn, rm } => U::Adc(rdn, rdn, rm, PLAIN, true),
        SbcReg { rdn, rm } => U::Sbc(rdn, rdn, rm, PLAIN, true),
        RsbImm { rd, rn } => U::RsbI(rd, rn, true, 0),
        MulReg { rdn, rn } => U::Mul(rdn, rdn, rn, true),
        LslImm { rd, rm, imm5: 0 } => U::Mov(rd, rm, PLAIN, true),
        LslImm { rd, rm, imm5 } => U::Mov(rd, rm, ImmShift::Lsl(imm5), true),
        LsrImm { rd, rm, imm5 } => U::Mov(
            rd,
            rm,
            ImmShift::Lsr(if imm5 == 0 { 32 } else { imm5 }),
            true,
        ),
        AsrImm { rd, rm, imm5 } => U::Mov(
            rd,
            rm,
            ImmShift::Asr(if imm5 == 0 { 32 } else { imm5 }),
            true,
        ),
        LslReg { rdn, rs } => U::Lsl(rdn, rdn, rs, true),
        LsrReg { rdn, rs } => U::Lsr(rdn, rdn, rs, true),
        AsrReg { rdn, rs } => U::Asr(rdn, rdn, rs, true),
        RorReg { rdn, rs } => U::Ror(rdn, rdn, rs, true),
        ShiftRegW {
            shift_type,
            rd,
            rn,
            rm,
            setflags,
        } if rn != 15 && rm != 15 => match shift_type {
            ShiftType::Lsl => U::Lsl(rd, rn, rm, setflags),
            ShiftType::Lsr => U::Lsr(rd, rn, rm, setflags),
            ShiftType::Asr => U::Asr(rd, rn, rm, setflags),
            ShiftType::Ror => U::Ror(rd, rn, rm, setflags),
            ShiftType::Rrx => return None,
        },

        MovwImm16 { rd, imm16 } => U::MovI(rd, LogicFlags::None, imm16.into()),
        MovtImm16 { rd, imm16 } => U::MovTop(rd, u32::from(imm16) << 16),
        AddwImm { rd, rn, imm12 } | SubwImm { rd, rn, imm12 } => {
            let mut offset = u32::from(imm12);
            if matches!(insn, SubwImm { .. }) {
                offset = offset.wrapping_neg();
            }
            if rn == 15 {
                U::MovI(
                    rd,
                    LogicFlags::None,
                    (addr.wrapping_add(4) & !3).wrapping_add(offset),
                )
            } else {
                U::AddI(rd, rn, false, offset)
            }
        }
        DataProcImm {
            op,
            rd,
            rn,
            imm12,
            setflags: s,
        } => {
            let (v, carry) = thumb_expand_imm_c(imm12.into(), false);
            let flags = if !s {
                LogicFlags::None
            } else if imm12 < 0x400 {
                LogicFlags::KeepCarry
            } else {
                LogicFlags::Carry(carry)
            };
            match op {
                D::Mov => U::MovI(rd, flags, v),
                D::Mvn => U::MovI(rd, flags, !v),
                _ if rn == 15 => return None,
                D::And => U::AndI(rd, rn, flags, v),
                D::Bic => U::AndI(rd, rn, flags, !v),
                D::Orr => U::OrrI(rd, rn, flags, v),
                D::Orn => U::OrrI(rd, rn, flags, !v),
                D::Eor => U::EorI(rd, rn, flags, v),
                D::Add => U::AddI(rd, rn, s, v),
                D::Sub => U::SubI(rd, rn, s, v),
                D::Adc => U::AdcI(rd, rn, s, v),
                D::Sbc => U::AdcI(rd, rn, s, !v),
                D::Rsb => U::RsbI(rd, rn, s, v),
                // These aliases encode Rd=15 and are outside FAST.
                D::Tst | D::Teq | D::Cmn | D::Cmp => return None,
            }
        }
        DataProcReg {
            op,
            rd,
            rn,
            rm,
            shift: h,
            setflags: s,
        } if rm != 15 => match op {
            D::Mov => U::Mov(rd, rm, h, s),
            D::Mvn => U::Mvn(rd, rm, h, s),
            _ if rn == 15 => return None,
            D::And => U::And(rd, rn, rm, h, s),
            D::Bic => U::Bic(rd, rn, rm, h, s),
            D::Orr => U::Orr(rd, rn, rm, h, s),
            D::Orn => U::Orn(rd, rn, rm, h, s),
            D::Eor => U::Eor(rd, rn, rm, h, s),
            D::Add => U::Add(rd, rn, rm, h, s),
            D::Sub => U::Sub(rd, rn, rm, h, s),
            D::Adc => U::Adc(rd, rn, rm, h, s),
            D::Sbc => U::Sbc(rd, rn, rm, h, s),
            D::Rsb => U::Rsb(rd, rn, rm, h, s),
            D::Tst | D::Teq | D::Cmn | D::Cmp => return None,
        },
        MulW { op, rd, rn, rm, ra } if rn != 15 && rm != 15 => match op {
            MulOp::Mul => U::Mul(rd, rn, rm, false),
            _ if ra == 15 => return None,
            MulOp::Mla => U::Mla(rd, rn, rm, ra),
            MulOp::Mls => U::Mls(rd, rn, rm, ra),
        },
        LongMul {
            op,
            rdlo,
            rdhi,
            rn,
            rm,
        } if rn != 15 && rm != 15 => match op {
            LongMulOp::Umull => U::Umull(rdlo, rdhi, rn, rm),
            LongMulOp::Smull => U::Smull(rdlo, rdhi, rn, rm),
            LongMulOp::Umlal => U::Umlal(rdlo, rdhi, rn, rm),
            LongMulOp::Smlal => U::Smlal(rdlo, rdhi, rn, rm),
            LongMulOp::Umaal => U::Umaal(rdlo, rdhi, rn, rm),
        },
        Sxtb { rd, rm } => U::Sxtb(rd, None, rm, 0),
        Sxth { rd, rm } => U::Sxth(rd, None, rm, 0),
        Uxtb { rd, rm } => U::Uxtb(rd, None, rm, 0),
        Uxth { rd, rm } => U::Uxth(rd, None, rm, 0),
        ExtendW {
            op,
            rd,
            rn,
            rm,
            rotation,
        } if rm != 15 && rn != Some(15) => match op {
            ExtendOp::Sxtb => U::Sxtb(rd, rn, rm, rotation),
            ExtendOp::Sxth => U::Sxth(rd, rn, rm, rotation),
            ExtendOp::Uxtb => U::Uxtb(rd, rn, rm, rotation),
            ExtendOp::Uxth => U::Uxth(rd, rn, rm, rotation),
        },
        Rev { rd, rm } => U::Rev(rd, rm),
        Rev16 { rd, rm } => U::Rev16(rd, rm),
        Revsh { rd, rm } => U::Revsh(rd, rm),
        ReverseW { op, rd, rm } if rm != 15 => match op {
            ReverseOp::Rev => U::Rev(rd, rm),
            ReverseOp::Rev16 => U::Rev16(rd, rm),
            ReverseOp::Revsh => U::Revsh(rd, rm),
        },
        Clz { rd, rm } if rm != 15 => U::Clz(rd, rm),
        Rbit { rd, rm } if rm != 15 => U::Rbit(rd, rm),
        Bfi { rd, rn, lsb, width } if rn != 15 => U::Insert(rd, rn, lsb, bitfield_mask(lsb, width)),
        Bfc { rd, lsb, width } => U::AndI(rd, rd, LogicFlags::None, !bitfield_mask(lsb, width)),
        Ubfx { rd, rn, lsb, width } if rn != 15 => U::Extract(rd, rn, lsb, bitfield_mask(0, width)),
        Sbfx { rd, rn, lsb, width } if rn != 15 => U::SignedExtract(rd, rn, lsb, 32 - width),
        _ => return None,
    })
}

#[inline(always)]
fn arithmetic<P: MainlineProfile>(
    r: &mut Registers<P>,
    rd: Option<u8>,
    x: u32,
    y: u32,
    carry: bool,
    flags: bool,
) {
    let (v, c, overflow) = add_with_carry(x, y, carry);
    if let Some(rd) = rd {
        r.write_reg(rd, v);
    }
    if flags {
        r.apsr.update_nz(v);
        r.apsr.c = c;
        r.apsr.v = overflow;
    }
}

#[inline(always)]
fn logic<P: MainlineProfile>(r: &mut Registers<P>, rd: u8, v: u32, flags: LogicFlags) {
    r.write_reg(rd, v);
    if !matches!(flags, LogicFlags::None) {
        r.apsr.update_nz(v);
        if let LogicFlags::Carry(c) = flags {
            r.apsr.c = c;
        }
    }
}

#[inline(always)]
fn shifted<P: MainlineProfile>(r: &mut Registers<P>, rd: u8, v: u32, c: bool, s: bool) {
    r.write_reg(rd, v);
    if s {
        r.apsr.update_nz(v);
        r.apsr.c = c;
    }
}

#[inline(always)]
fn extend<P: MainlineProfile>(r: &mut Registers<P>, rd: u8, rn: Option<u8>, v: u32) {
    let base = match rn {
        Some(n) => r.read_reg(n),
        None => 0,
    };
    r.write_reg(rd, base.wrapping_add(v));
}

#[inline(always)]
fn pair<P: MainlineProfile>(r: &mut Registers<P>, lo: u8, hi: u8, value: u64) {
    r.write_reg(lo, value as u32);
    r.write_reg(hi, (value >> 32) as u32);
}

#[inline(always)]
fn product<P: MainlineProfile>(r: &Registers<P>, n: u8, m: u8, signed: bool) -> u64 {
    let x = r.read_reg(n);
    let y = r.read_reg(m);
    if signed {
        (i64::from(x as i32) * i64::from(y as i32)) as u64
    } else {
        u64::from(x) * u64::from(y)
    }
}

#[inline(always)]
fn acc<P: MainlineProfile>(r: &Registers<P>, lo: u8, hi: u8) -> u64 {
    (u64::from(r.read_reg(hi)) << 32) | u64::from(r.read_reg(lo))
}

impl Uop {
    #[inline(always)]
    pub(super) fn execute<P: MainlineProfile>(self, r: &mut Registers<P>, next: u8) -> u8 {
        use Uop::*;
        let c = r.apsr.c;
        match self {
            Nop => {}
            Jump(dest) => return dest,
            Cond(cond, dest) => {
                if eval_condition(cond, &r.apsr) {
                    return dest;
                }
            }
            CompareZero(n, zero, dest) => {
                if (r.read_reg(n) == 0) == zero {
                    return dest;
                }
            }
            Link(link, dest) => {
                r.set_lr(link);
                return dest;
            }
            MovTop(d, v) => r.write_reg(d, (r.read_reg(d) & 0xffff) | v),
            MovI(d, f, v) => logic(r, d, v, f),
            AndI(d, n, f, v) => logic(r, d, r.read_reg(n) & v, f),
            OrrI(d, n, f, v) => logic(r, d, r.read_reg(n) | v, f),
            EorI(d, n, f, v) => logic(r, d, r.read_reg(n) ^ v, f),
            Tst(n, m) => r.apsr.update_nz(r.read_reg(n) & r.read_reg(m)),
            Mov(d, m, h, s) => {
                let (v, carry) = apply_imm_shift_c(h, r.read_reg(m), c);
                shifted(r, d, v, carry, s);
            }
            Mvn(d, m, h, s) => {
                let (v, carry) = apply_imm_shift_c(h, r.read_reg(m), c);
                shifted(r, d, !v, carry, s);
            }
            And(d, n, m, h, s) => {
                let (v, carry) = apply_imm_shift_c(h, r.read_reg(m), c);
                shifted(r, d, r.read_reg(n) & v, carry, s);
            }
            Bic(d, n, m, h, s) => {
                let (v, carry) = apply_imm_shift_c(h, r.read_reg(m), c);
                shifted(r, d, r.read_reg(n) & !v, carry, s);
            }
            Orr(d, n, m, h, s) => {
                let (v, carry) = apply_imm_shift_c(h, r.read_reg(m), c);
                shifted(r, d, r.read_reg(n) | v, carry, s);
            }
            Orn(d, n, m, h, s) => {
                let (v, carry) = apply_imm_shift_c(h, r.read_reg(m), c);
                shifted(r, d, r.read_reg(n) | !v, carry, s);
            }
            Eor(d, n, m, h, s) => {
                let (v, carry) = apply_imm_shift_c(h, r.read_reg(m), c);
                shifted(r, d, r.read_reg(n) ^ v, carry, s);
            }
            Lsl(d, n, m, s) => {
                let (v, carry) = lsl_c(r.read_reg(n), r.read_reg(m) & 255, c);
                shifted(r, d, v, carry, s);
            }
            Lsr(d, n, m, s) => {
                let (v, carry) = lsr_c(r.read_reg(n), r.read_reg(m) & 255, c);
                shifted(r, d, v, carry, s);
            }
            Asr(d, n, m, s) => {
                let (v, carry) = asr_c(r.read_reg(n), r.read_reg(m) & 255, c);
                shifted(r, d, v, carry, s);
            }
            Ror(d, n, m, s) => {
                let (v, carry) = ror_c(r.read_reg(n), r.read_reg(m) & 255, c);
                shifted(r, d, v, carry, s);
            }
            CmpI(n, v) => arithmetic(r, None, r.read_reg(n), !v, true, true),
            Cmp(n, m) => arithmetic(r, None, r.read_reg(n), !r.read_reg(m), true, true),
            Cmn(n, m) => arithmetic(r, None, r.read_reg(n), r.read_reg(m), false, true),
            AddI(d, n, s, v) => arithmetic(r, Some(d), r.read_reg(n), v, false, s),
            SubI(d, n, s, v) => arithmetic(r, Some(d), r.read_reg(n), !v, true, s),
            AdcI(d, n, s, v) => arithmetic(r, Some(d), r.read_reg(n), v, c, s),
            RsbI(d, n, s, v) => arithmetic(r, Some(d), !r.read_reg(n), v, true, s),
            Add(d, n, m, h, s) => arithmetic(
                r,
                Some(d),
                r.read_reg(n),
                apply_imm_shift_c(h, r.read_reg(m), c).0,
                false,
                s,
            ),
            Sub(d, n, m, h, s) => arithmetic(
                r,
                Some(d),
                r.read_reg(n),
                !apply_imm_shift_c(h, r.read_reg(m), c).0,
                true,
                s,
            ),
            Adc(d, n, m, h, s) => arithmetic(
                r,
                Some(d),
                r.read_reg(n),
                apply_imm_shift_c(h, r.read_reg(m), c).0,
                c,
                s,
            ),
            Sbc(d, n, m, h, s) => arithmetic(
                r,
                Some(d),
                r.read_reg(n),
                !apply_imm_shift_c(h, r.read_reg(m), c).0,
                c,
                s,
            ),
            Rsb(d, n, m, h, s) => arithmetic(
                r,
                Some(d),
                !r.read_reg(n),
                apply_imm_shift_c(h, r.read_reg(m), c).0,
                true,
                s,
            ),
            Mul(d, n, m, s) => {
                let v = r.read_reg(n).wrapping_mul(r.read_reg(m));
                r.write_reg(d, v);
                if s {
                    r.apsr.update_nz(v);
                }
            }
            Mla(d, n, m, a) => r.write_reg(
                d,
                r.read_reg(a)
                    .wrapping_add(r.read_reg(n).wrapping_mul(r.read_reg(m))),
            ),
            Mls(d, n, m, a) => r.write_reg(
                d,
                r.read_reg(a)
                    .wrapping_sub(r.read_reg(n).wrapping_mul(r.read_reg(m))),
            ),
            Umull(lo, hi, n, m) => pair(r, lo, hi, product(r, n, m, false)),
            Smull(lo, hi, n, m) => pair(r, lo, hi, product(r, n, m, true)),
            Umlal(lo, hi, n, m) => pair(
                r,
                lo,
                hi,
                product(r, n, m, false).wrapping_add(acc(r, lo, hi)),
            ),
            Smlal(lo, hi, n, m) => pair(
                r,
                lo,
                hi,
                product(r, n, m, true).wrapping_add(acc(r, lo, hi)),
            ),
            Umaal(lo, hi, n, m) => pair(
                r,
                lo,
                hi,
                product(r, n, m, false) + u64::from(r.read_reg(lo)) + u64::from(r.read_reg(hi)),
            ),
            Sxtb(d, n, m, a) => extend(
                r,
                d,
                n,
                r.read_reg(m).rotate_right(a.into()) as i8 as i32 as u32,
            ),
            Sxth(d, n, m, a) => extend(
                r,
                d,
                n,
                r.read_reg(m).rotate_right(a.into()) as i16 as i32 as u32,
            ),
            Uxtb(d, n, m, a) => extend(r, d, n, r.read_reg(m).rotate_right(a.into()) & 255),
            Uxth(d, n, m, a) => extend(r, d, n, r.read_reg(m).rotate_right(a.into()) & 65535),
            Rev(d, m) => r.write_reg(d, r.read_reg(m).swap_bytes()),
            Rev16(d, m) => r.write_reg(d, r.read_reg(m).swap_bytes().rotate_left(16)),
            Revsh(d, m) => r.write_reg(d, (r.read_reg(m) as u16).swap_bytes() as i16 as i32 as u32),
            Clz(d, m) => r.write_reg(d, r.read_reg(m).leading_zeros()),
            Rbit(d, m) => r.write_reg(d, r.read_reg(m).reverse_bits()),
            Insert(d, n, lsb, mask) => {
                r.write_reg(d, (r.read_reg(d) & !mask) | ((r.read_reg(n) << lsb) & mask))
            }
            Extract(d, n, lsb, mask) => r.write_reg(d, (r.read_reg(n) >> lsb) & mask),
            SignedExtract(d, n, lsb, pad) => {
                r.write_reg(d, (((r.read_reg(n) >> lsb) << pad) as i32 >> pad) as u32)
            }
        }
        next
    }
}
