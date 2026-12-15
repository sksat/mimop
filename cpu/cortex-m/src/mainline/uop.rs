//! Unpredicated blocks keep PC implicit until exit. Fold every PC
//! source while lowering, including literal bases and register offsets.

use super::decode::{
    DataProcOp as D, DecodedInsn, ExtendOp, ImmShift, LoadStoreOp as M, LongMulOp, MulOp,
    ReverseOp, ShiftType, thumb_expand_imm_c,
};
use super::execute::{
    CpuError, LoweredMultiple, add_with_carry, apply_imm_shift_c, asr_c, bitfield_mask,
    eval_condition, execute_load_store_at, execute_load_store_imm, lsl_c, lsr_c, ror_c,
};
use super::execute_int::{execute_dual, load_dual_at};
use super::state::{CpuState, Registers};
use super::{MainlineProfile, fp, softfp};
use essiun_core::bus::BusAccessor;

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
pub(super) enum DualMode {
    Offset,
    Pre,
    Post,
}

#[derive(Clone, Copy)]
pub(super) enum Uop {
    Offset(M, u8, u8, u32),
    Immediate(M, u8, u8, i16, bool, bool),
    Register(M, u8, u8, u8, u8),
    Literal(M, u8, u32),
    DualLiteral(u8, u8, u32),
    Dual(bool, u8, u8, u8, i16, DualMode),
    Multiple(LoweredMultiple),
    Fp(fp::FpReg),
    FpImm(u8, u32),
    FpscrImm(u32),
    FpOffset(fp::Transfer, u8, u8, u32),
    FpMultiple(fp::Multiple),
    SpImm(u8, bool, bool, u32),
    SpReg(u8, ImmShift, bool, bool),
    Bx(u8),
    Blx(u8, u32),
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

pub(super) fn lower(
    insn: &DecodedInsn,
    addr: u32,
    width: u8,
    dest: u8,
    in_it: bool,
) -> Option<Uop> {
    use DecodedInsn::*;
    const PLAIN: ImmShift = ImmShift::None;
    use Uop as U;

    let literal = |offset| (addr.wrapping_add(4) & !3).wrapping_add(offset);
    let fp_offset = |op, sd, rn, imm: i32| {
        let offset = if rn == 15 {
            literal(imm as u32)
        } else {
            imm as u32
        };
        U::FpOffset(op, sd, rn, offset)
    };
    Some(match *insn {
        VmovImmF32 { sd, imm32 } => U::FpImm(sd, imm32),
        Vmsr { rt: 15 } => U::FpscrImm(addr & softfp::FPSCR_MASK),
        Vldr { sd, rn, imm } => fp_offset(fp::Transfer::Vldr, sd, rn, imm),
        Vstr { sd, rn, imm } => fp_offset(fp::Transfer::Vstr, sd, rn, imm),
        Vldr64 { dd, rn, imm } => fp_offset(fp::Transfer::Vldr64, 2 * dd, rn, imm),
        Vstr64 { dd, rn, imm } => fp_offset(fp::Transfer::Vstr64, 2 * dd, rn, imm),
        Vldm {
            rn,
            sd,
            count,
            add,
            wback,
            fx,
        }
        | Vstm {
            rn,
            sd,
            count,
            add,
            wback,
            fx,
        } => U::FpMultiple(fp::Multiple {
            load: matches!(insn, Vldm { .. }),
            rn,
            sd,
            count,
            add,
            wback,
            fx,
        }),
        LdrImm { rt, rn, imm5 } => U::Offset(M::Ldr, rt, rn, u32::from(imm5) * 4),
        StrImm { rt, rn, imm5 } => U::Offset(M::Str, rt, rn, u32::from(imm5) * 4),
        LdrbImm { rt, rn, imm5 } => U::Offset(M::Ldrb, rt, rn, imm5.into()),
        StrbImm { rt, rn, imm5 } => U::Offset(M::Strb, rt, rn, imm5.into()),
        LdrhImm { rt, rn, imm5 } => U::Offset(M::Ldrh, rt, rn, u32::from(imm5) * 2),
        StrhImm { rt, rn, imm5 } => U::Offset(M::Strh, rt, rn, u32::from(imm5) * 2),
        LdrSpImm { rt, imm8 } => U::Offset(M::Ldr, rt, 13, u32::from(imm8) * 4),
        StrSpImm { rt, imm8 } => U::Offset(M::Str, rt, 13, u32::from(imm8) * 4),
        LdrReg { rt, rn, rm } => U::Register(M::Ldr, rt, rn, rm, 0),
        StrReg { rt, rn, rm } => U::Register(M::Str, rt, rn, rm, 0),
        LdrbReg { rt, rn, rm } => U::Register(M::Ldrb, rt, rn, rm, 0),
        StrbReg { rt, rn, rm } => U::Register(M::Strb, rt, rn, rm, 0),
        LdrhReg { rt, rn, rm } => U::Register(M::Ldrh, rt, rn, rm, 0),
        StrhReg { rt, rn, rm } => U::Register(M::Strh, rt, rn, rm, 0),
        LdrsbReg { rt, rn, rm } => U::Register(M::Ldrsb, rt, rn, rm, 0),
        LdrshReg { rt, rn, rm } => U::Register(M::Ldrsh, rt, rn, rm, 0),
        LdrLiteral { rt, imm8 } => U::Literal(M::Ldr, rt, literal(u32::from(imm8) * 4)),
        LoadStoreLiteral { op, rt, imm } if rt != 15 => U::Literal(op, rt, literal(imm as u32)),
        LoadStoreImm {
            op,
            rt,
            rn,
            imm,
            index,
            wback,
            unpriv: false,
        } if rt != 15 => U::Immediate(op, rt, rn, imm as i16, index, wback),
        LoadStoreReg {
            op,
            rt,
            rn,
            rm,
            shift,
        } if rt != 15 => {
            // The ordinary register-offset path reads raw R15, unlike a literal.
            if rm == 15 {
                U::Offset(op, rt, rn, addr << shift)
            } else {
                U::Register(op, rt, rn, rm, shift)
            }
        }
        LdrdLiteral { rt, rt2, imm } => U::DualLiteral(rt, rt2, literal(imm as u32)),
        LoadStoreDual {
            load,
            rt,
            rt2,
            rn,
            imm,
            index,
            wback,
        } => {
            let mode = match (index, wback) {
                (true, false) => DualMode::Offset,
                (true, true) => DualMode::Pre,
                (false, true) => DualMode::Post,
                _ => return None,
            };
            U::Dual(load, rt, rt2, rn, imm as i16, mode)
        }
        Push { .. } | Pop { .. } | Ldm { .. } | Stm { .. } | LdmW { .. } | StmW { .. } => {
            U::Multiple(LoweredMultiple::lower(insn))
        }

        Nop | It { .. } => U::Nop,
        BranchCond { cond, .. } | BranchCondWide { cond, .. } => U::Cond(cond, dest),
        BranchUncond { .. } | BranchUncondWide { .. } => U::Jump(dest),
        Cbz { rn, .. } => U::CompareZero(rn, true, dest),
        Cbnz { rn, .. } => U::CompareZero(rn, false, dest),
        Bx { rm } => U::Bx(rm),
        Blx { rm } => U::Blx(rm, addr.wrapping_add(width.into()) | 1),
        Bl { .. } => U::Link(addr.wrapping_add(width.into()) | 1, dest),

        MovsImm8 { rd, imm8 } => U::MovI(
            rd,
            if in_it {
                LogicFlags::None
            } else {
                LogicFlags::KeepCarry
            },
            imm8.into(),
        ),
        MovRegHigh { rd, rm } if rm != 15 => U::Mov(rd, rm, PLAIN, false),
        AddRegHigh { rd, rm } if rm != 15 => U::Add(rd, rd, rm, PLAIN, false),
        CmpRegHigh { rn, rm } if rn != 15 && rm != 15 => U::Cmp(rn, rm),
        AddReg3 { rd, rn, rm } => U::Add(rd, rn, rm, PLAIN, !in_it),
        SubReg3 { rd, rn, rm } => U::Sub(rd, rn, rm, PLAIN, !in_it),
        AddImm3 { rd, rn, imm3 } => U::AddI(rd, rn, !in_it, imm3.into()),
        SubImm3 { rd, rn, imm3 } => U::SubI(rd, rn, !in_it, imm3.into()),
        AddImm8 { rdn, imm8 } => U::AddI(rdn, rdn, !in_it, imm8.into()),
        SubImm8 { rdn, imm8 } => U::SubI(rdn, rdn, !in_it, imm8.into()),
        CmpImm8 { rn, imm8 } => U::CmpI(rn, imm8.into()),
        CmpReg { rn, rm } => U::Cmp(rn, rm),
        CmnReg { rn, rm } => U::Cmn(rn, rm),
        TstReg { rn, rm } => U::Tst(rn, rm),
        AndReg { rdn, rm } => U::And(rdn, rdn, rm, PLAIN, !in_it),
        EorReg { rdn, rm } => U::Eor(rdn, rdn, rm, PLAIN, !in_it),
        OrrReg { rdn, rm } => U::Orr(rdn, rdn, rm, PLAIN, !in_it),
        BicReg { rdn, rm } => U::Bic(rdn, rdn, rm, PLAIN, !in_it),
        MvnReg { rd, rm } => U::Mvn(rd, rm, PLAIN, !in_it),
        AdcReg { rdn, rm } => U::Adc(rdn, rdn, rm, PLAIN, !in_it),
        SbcReg { rdn, rm } => U::Sbc(rdn, rdn, rm, PLAIN, !in_it),
        RsbImm { rd, rn } => U::RsbI(rd, rn, !in_it, 0),
        MulReg { rdn, rn } => U::Mul(rdn, rdn, rn, !in_it),
        LslImm { rd, rm, imm5: 0 } => U::Mov(rd, rm, PLAIN, !in_it),
        LslImm { rd, rm, imm5 } => U::Mov(rd, rm, ImmShift::Lsl(imm5), !in_it),
        LsrImm { rd, rm, imm5 } => U::Mov(
            rd,
            rm,
            ImmShift::Lsr(if imm5 == 0 { 32 } else { imm5 }),
            !in_it,
        ),
        AsrImm { rd, rm, imm5 } => U::Mov(
            rd,
            rm,
            ImmShift::Asr(if imm5 == 0 { 32 } else { imm5 }),
            !in_it,
        ),
        LslReg { rdn, rs } => U::Lsl(rdn, rdn, rs, !in_it),
        LsrReg { rdn, rs } => U::Lsr(rdn, rdn, rs, !in_it),
        AsrReg { rdn, rs } => U::Asr(rdn, rdn, rs, !in_it),
        RorReg { rdn, rs } => U::Ror(rdn, rdn, rs, !in_it),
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

        Adr { rd, imm8 } => U::MovI(rd, LogicFlags::None, literal(u32::from(imm8) * 4)),
        AddSpImm { rd, imm8 } => U::AddI(rd, 13, false, u32::from(imm8) * 4),
        AddSpSp { imm7 } => U::SpImm(13, false, false, u32::from(imm7) * 4),
        SubSpSp { imm7 } => U::SpImm(13, true, false, u32::from(imm7) * 4),
        MovwImm16 { rd, imm16 } => U::MovI(rd, LogicFlags::None, imm16.into()),
        MovtImm16 { rd, imm16 } => U::MovTop(rd, u32::from(imm16) << 16),
        AddwImm { rd, rn, imm12 } | SubwImm { rd, rn, imm12 } => {
            let mut offset = u32::from(imm12);
            if matches!(insn, SubwImm { .. }) {
                offset = offset.wrapping_neg();
            }
            if rd == 13 {
                U::SpImm(
                    rn,
                    false,
                    false,
                    if rn == 15 { literal(offset) } else { offset },
                )
            } else if rn == 15 {
                U::MovI(rd, LogicFlags::None, literal(offset))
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
                D::Add | D::Sub if rd == 13 => U::SpImm(rn, matches!(op, D::Sub), s, v),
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
            D::Add | D::Sub if rd == 13 && rn == 13 => U::SpReg(rm, h, matches!(op, D::Sub), s),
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
        _ => U::Fp(fp::FpReg::lower(insn)?),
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
    pub(super) fn is_vfp(&self) -> bool {
        use Uop::*;
        matches!(
            self,
            Fp(..) | FpImm(..) | FpscrImm(..) | FpOffset(..) | FpMultiple(..)
        )
    }

    // All VFP instructions carry MEM in the reference executor.
    #[inline(always)]
    pub(super) fn is_memory(&self) -> bool {
        use Uop::*;
        matches!(
            self,
            Offset(..)
                | Immediate(..)
                | Register(..)
                | Literal(..)
                | DualLiteral(..)
                | Dual(..)
                | Multiple(..)
        ) || self.is_vfp()
    }

    #[inline(always)]
    pub(super) fn execute_memory<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
        &self,
        state: &mut CpuState<P>,
        bus: &mut B,
        ctx: &Ctx,
    ) -> Result<(), CpuError<P>> {
        use Uop::*;
        let (op, rt, addr) = match *self {
            Fp(op) => {
                op.execute(state);
                return Ok(());
            }
            FpImm(sd, value) => {
                state.s[sd as usize] = value;
                return Ok(());
            }
            FpscrImm(value) => {
                state.fpscr = value;
                return Ok(());
            }
            FpOffset(op, sd, rn, offset) => {
                let addr = if rn == 15 {
                    offset
                } else {
                    state.read_reg(rn).wrapping_add(offset)
                };
                return fp::transfer(state, bus, ctx, op, sd, addr);
            }
            FpMultiple(op) => return fp::transfer_multiple(state, bus, ctx, op),
            Offset(op, t, n, offset) => (op, t, state.read_reg(n).wrapping_add(offset)),
            Register(op, t, n, m, shift) => (
                op,
                t,
                state.read_reg(n).wrapping_add(state.read_reg(m) << shift),
            ),
            Literal(op, t, addr) => (op, t, addr),
            Immediate(op, t, n, imm, index, wback) => {
                return execute_load_store_imm(state, bus, ctx, op, t, n, imm.into(), index, wback);
            }
            DualLiteral(t, t2, addr) => return load_dual_at(state, bus, ctx, t, t2, addr),
            Dual(load, t, t2, n, imm, mode) => {
                return execute_dual(
                    state,
                    bus,
                    ctx,
                    load,
                    t,
                    t2,
                    n,
                    imm.into(),
                    !matches!(mode, DualMode::Post),
                    !matches!(mode, DualMode::Offset),
                );
            }
            Multiple(transfer) => {
                return transfer.execute(state, bus, ctx);
            }
            _ => unreachable!("expected memory operation"),
        };
        execute_load_store_at(state, bus, ctx, op, rt, addr)
    }

    #[inline(always)]
    pub(super) fn is_checked_sp(&self) -> bool {
        matches!(self, Uop::SpImm(..) | Uop::SpReg(..))
    }

    #[inline(always)]
    pub(super) fn execute_checked_sp<Ctx, B: BusAccessor<Ctx>, P: MainlineProfile>(
        &self,
        state: &mut CpuState<P>,
        bus: &mut B,
        ctx: &Ctx,
    ) -> Result<(), CpuError<P>> {
        let (sp, apsr) = (state.sp(), state.apsr);
        let (base, v, sub, flags) = match *self {
            Uop::SpImm(n, sub, s, v) => {
                // PC-relative forms already include the aligned instruction address.
                let base = if n == 15 { 0 } else { state.read_reg(n) };
                (base, v, sub, s)
            }
            Uop::SpReg(m, h, sub, s) => {
                let v = apply_imm_shift_c(h, state.read_reg(m), apsr.c).0;
                (sp, v, sub, s)
            }
            _ => unreachable!("expected checked SP arithmetic"),
        };
        arithmetic(
            &mut state.reg,
            Some(13),
            base,
            if sub { !v } else { v },
            sub,
            flags,
        );
        super::block::check_sp_result(state, bus, ctx, sp, apsr)
    }

    #[inline(always)]
    pub(super) fn execute<P: MainlineProfile>(&self, r: &mut Registers<P>, next: u8) -> u8 {
        use Uop::*;
        let c = r.apsr.c;
        match *self {
            Offset(..) | Immediate(..) | Register(..) | Literal(..) | DualLiteral(..)
            | Dual(..) | Multiple(..) | Fp(..) | FpImm(..) | FpscrImm(..) | FpOffset(..)
            | FpMultiple(..) | SpImm(..) | SpReg(..) | Bx(..) | Blx(..) => {
                unreachable!("expected register operation")
            }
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
