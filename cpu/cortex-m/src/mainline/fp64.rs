//! DDI 0403E A6.4 / DDI 0553 C2.3. Only data processing depends on
//! double precision. Transfers use the shared D16 bank on SP profiles too.

use super::decode::{DecodedInsn, FpRounding};
use super::execute::eval_condition;
use super::fp::resolve;
use super::profile::MainlineProfile;
use super::softfp::Rounding;
use super::softfp64 as fp;
use super::state::CpuState;

/// Three-register FPv5-D16 operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreeOp {
    /// VMLA.F64. Multiply and accumulate.
    Mla,
    /// VMLS.F64. Multiply and subtract.
    Mls,
    /// VNMLA.F64. Negated sum of accumulator and product.
    Nmla,
    /// VNMLS.F64. Product minus accumulator.
    Nmls,
    /// VNMUL.F64. Negated product.
    Nmul,
    /// VMUL.F64. Multiplication.
    Mul,
    /// VADD.F64. Addition.
    Add,
    /// VSUB.F64. Subtraction.
    Sub,
    /// VDIV.F64. Division.
    Div,
    /// VFMA.F64. Fused multiply-add.
    Fma,
    /// VFMS.F64. Fused multiply-subtract.
    Fms,
    /// VFNMA.F64. Fused negated sum of accumulator and product.
    Fnma,
    /// VFNMS.F64. Fused product minus accumulator.
    Fnms,
    /// VSEL.F64. Selection by APSR condition code (EQ, VS, GE or GT).
    Select(
        /// ARM condition code.
        u8,
    ),
    /// VMAXNM.F64. Maximum number.
    MaxNum,
    /// VMINNM.F64. Minimum number.
    MinNum,
}

/// Double-precision FPv5-D16 data processing with architectural register indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fp64Insn {
    /// Three-register arithmetic or conditional selection.
    Three {
        /// Operation on Dn and Dm.
        op: ThreeOp,
        /// Destination D register and accumulator for multiply-accumulate forms.
        dd: u8,
        /// First source D register.
        dn: u8,
        /// Second source D register.
        dm: u8,
    },
    /// VMOV.F64 immediate.
    Imm {
        /// Destination D register.
        dd: u8,
        /// Encoded imm8 for VFPExpandImm.
        imm: u8,
    },
    /// VMOV.F64 register.
    Mov {
        /// Destination D register.
        dd: u8,
        /// Source D register.
        dm: u8,
    },
    /// VABS.F64 absolute value.
    Abs {
        /// Destination D register.
        dd: u8,
        /// Source D register.
        dm: u8,
    },
    /// VNEG.F64 sign inversion.
    Neg {
        /// Destination D register.
        dd: u8,
        /// Source D register.
        dm: u8,
    },
    /// VSQRT.F64 square root.
    Sqrt {
        /// Destination D register.
        dd: u8,
        /// Source D register.
        dm: u8,
    },
    /// VCMP.F64 or VCMPE.F64, updating FPSCR.NZCV.
    Compare {
        /// Left operand D register.
        dd: u8,
        /// Right operand D register, or None for #0.0.
        dm: Option<u8>,
        /// VCMPE raises invalid even for quiet NaNs.
        signaling: bool,
    },
    /// VRINT{R,Z,X,A,N,P,M}.F64 round to integral value.
    Round {
        /// Destination D register.
        dd: u8,
        /// Source D register.
        dm: u8,
        /// Rounding rule or FPSCR selection.
        mode: FpRounding,
        /// VRINTX reports inexact results in FPSCR.IXC.
        exact: bool,
    },
    /// VCVT.F64.F32 widening conversion.
    FromSingle {
        /// Destination D register.
        dd: u8,
        /// Source S register.
        sm: u8,
    },
    /// VCVT.F32.F64 narrowing conversion.
    ToSingle {
        /// Destination S register.
        sd: u8,
        /// Source D register.
        dm: u8,
    },
    /// VCVTB/VCVTT.F64.F16 widening conversion.
    FromHalf {
        /// Destination D register.
        dd: u8,
        /// Source S register.
        sm: u8,
        /// VCVTT selects the upper half of the S register, VCVTB the lower.
        top: bool,
    },
    /// VCVTB/VCVTT.F16.F64 narrowing conversion.
    ToHalf {
        /// Destination S register.
        sd: u8,
        /// Source D register.
        dm: u8,
        /// VCVTT selects the upper half of the S register, VCVTB the lower.
        top: bool,
    },
    /// VCVT.F64.S32 or VCVT.F64.U32.
    FromInt {
        /// Destination D register.
        dd: u8,
        /// Source S register.
        sm: u8,
        /// Use unsigned integer representation.
        unsigned: bool,
    },
    /// VCVT{R,A,N,P,M} or VCVT from F64 to S32 or U32.
    ToInt {
        /// Destination S register.
        sd: u8,
        /// Source D register.
        dm: u8,
        /// Use unsigned integer representation.
        unsigned: bool,
        /// Rounding rule or FPSCR selection.
        mode: FpRounding,
    },
    /// VCVT between F64 and fixed point, in place.
    Fixed {
        /// Source and destination D register.
        dd: u8,
        /// Convert from F64 to fixed point when set, to F64 otherwise.
        to_fixed: bool,
        /// Use unsigned integer representation.
        unsigned: bool,
        /// Integer width in bits (16 or 32).
        size: u8,
        /// Number of fractional bits.
        fbits: u8,
    },
}

pub(super) fn decode(hw1: u16, hw2: u16) -> Option<DecodedInsn> {
    // CP10 carries the widening conversion because sz describes its source.
    if hw1 & 0xffbf == 0xeeb7 && hw2 & 0x0fd0 == 0x0ac0 {
        return Some(if hw1 & 0x40 == 0 {
            DecodedInsn::Fp64(Fp64Insn::FromSingle {
                dd: (hw2 >> 12) as u8,
                sm: sreg(hw2),
            })
        } else {
            DecodedInsn::Undefined { halfword: hw1 }
        });
    }
    if hw1 & 0xef00 != 0xee00 || hw2 & 0x0f10 != 0x0b00 {
        return None;
    }
    Some(cp11(hw1, hw2).map_or(DecodedInsn::Undefined { halfword: hw1 }, DecodedInsn::Fp64))
}

// Vm:M is also the fixed-point scale encoding imm4:i.
fn sreg(hw2: u16) -> u8 {
    ((hw2 & 15) << 1 | (hw2 >> 5) & 1) as u8
}

fn cp11(hw1: u16, hw2: u16) -> Option<Fp64Insn> {
    use Fp64Insn::*;
    use FpRounding::*;
    use ThreeOp::*;
    let t = hw1 & 0x1000 != 0;
    let opc1 = (hw1 >> 4) & 0xb;
    let dd = (hw2 >> 12) as u8;
    let dn = (hw1 & 15) as u8;
    let dm = (hw2 & 15) as u8;
    let d = hw1 & 0x40 != 0;
    let n = hw2 & 0x80 != 0;
    let m = hw2 & 0x20 != 0;
    let op = hw2 & 0x40 != 0;
    if opc1 != 0xb {
        if d || n || m {
            return None;
        }
        let op = match (t, opc1, op) {
            (false, 0, false) => Mla,
            (false, 0, true) => Mls,
            (false, 1, false) => Nmls,
            (false, 1, true) => Nmla,
            (false, 2, false) => Mul,
            (false, 2, true) => Nmul,
            (false, 3, false) => Add,
            (false, 3, true) => Sub,
            (false, 8, false) => Div,
            (false, 9, false) => Fnms,
            (false, 9, true) => Fnma,
            (false, 10, false) => Fma,
            (false, 10, true) => Fms,
            (true, 0..=3, false) => Select([0, 6, 10, 12][opc1 as usize]),
            (true, 8, false) => MaxNum,
            (true, 8, true) => MinNum,
            _ => return None,
        };
        return Some(Three { op, dd, dn, dm });
    }
    if !op {
        return (!t && !d && !n && !m).then_some(Imm {
            dd,
            imm: dn << 4 | dm,
        });
    }

    // In the two-register group N selects an operation. D/M can be
    // low S-register bits, so reject high D registers per operand.
    let opc2 = dn;
    let sd = dd << 1 | u8::from(d);
    let sm = sreg(hw2);
    if t {
        let mode = [TiesAway, TiesEven, PlusInf, MinusInf][(opc2 & 3) as usize];
        return match opc2 {
            8..=11 if !n && !d && !m => Some(Round {
                dd,
                dm,
                mode,
                exact: false,
            }),
            12..=15 if !m => Some(ToInt {
                sd,
                dm,
                unsigned: !n,
                mode,
            }),
            _ => None,
        };
    }
    let dd_dm = !d && !m;
    Some(match opc2 {
        0 if dd_dm => {
            if n {
                Abs { dd, dm }
            } else {
                Mov { dd, dm }
            }
        }
        1 if dd_dm => {
            if n {
                Sqrt { dd, dm }
            } else {
                Neg { dd, dm }
            }
        }
        2 if !d => FromHalf { dd, sm, top: n },
        3 if !m => ToHalf { sd, dm, top: n },
        4 if dd_dm => Compare {
            dd,
            dm: Some(dm),
            signaling: n,
        },
        // Choose UNDEFINED for nonzero (0) Vm bits ("Invalid VCMP zero").
        5 if dd_dm && dm == 0 => Compare {
            dd,
            dm: None,
            signaling: n,
        },
        6 if dd_dm => Round {
            dd,
            dm,
            mode: if n { Zero } else { Fpscr },
            exact: false,
        },
        7 if n && !m => ToSingle { sd, dm },
        7 if !n && dd_dm => Round {
            dd,
            dm,
            mode: Fpscr,
            exact: true,
        },
        8 if !d => FromInt {
            dd,
            sm,
            unsigned: !n,
        },
        10 | 11 | 14 | 15 if !d => {
            let size: u8 = if n { 32 } else { 16 };
            Fixed {
                dd,
                to_fixed: opc2 & 4 != 0,
                unsigned: opc2 & 1 != 0,
                size,
                // Choose UNDEFINED for UNPREDICTABLE imm4:i > size ("Invalid fixed scale").
                fbits: size.checked_sub(sm)?,
            }
        }
        12 | 13 if !m => ToInt {
            sd,
            dm,
            unsigned: opc2 == 12,
            mode: if n { Zero } else { Fpscr },
        },
        _ => return None,
    })
}

const SIGN: u64 = 1 << 63;

fn read(s: &[u32; 32], d: u8) -> u64 {
    let i = d as usize * 2;
    s[i] as u64 | ((s[i + 1] as u64) << 32)
}

fn expand(imm: u8) -> u64 {
    let exp = if imm & 64 == 0 { 0x400 } else { 0x3fc };
    ((imm as u64 >> 7) << 63) | (exp << 52) | (((imm & 63) as u64) << 48)
}

#[inline(never)]
pub(super) fn execute<P: MainlineProfile>(state: &mut CpuState<P>, insn: &Fp64Insn) -> bool {
    use Fp64Insn::*;
    use ThreeOp::*;
    let s = &state.reg.s;
    let mut flags = state.fpscr;
    let f = &mut flags;
    // Delay writeback until all aliased S/D sources have been consumed.
    let result = match *insn {
        Three { op, dd, dn, dm } => {
            let (d, a, b) = (read(s, dd), read(s, dn), read(s, dm));
            let value = match op {
                // DDI 0553 FPMul rounds before FPAdd. Negating the
                // rounded product also preserves the specified NaN sign.
                Mla | Mls | Nmla | Nmls => {
                    let p = fp::mul(f, a, b);
                    let acc = if matches!(op, Nmla | Nmls) {
                        d ^ SIGN
                    } else {
                        d
                    };
                    let product = if matches!(op, Mls | Nmla) {
                        p ^ SIGN
                    } else {
                        p
                    };
                    fp::add(f, acc, product)
                }
                Mul => fp::mul(f, a, b),
                Nmul => fp::mul(f, a, b) ^ SIGN,
                Add => fp::add(f, a, b),
                Sub => fp::sub(f, a, b),
                Div => fp::div(f, a, b),
                Fma => fp::mul_add(f, d, a, b),
                Fms => fp::mul_add(f, d, a ^ SIGN, b),
                Fnma => fp::mul_add(f, d ^ SIGN, a ^ SIGN, b),
                Fnms => fp::mul_add(f, d ^ SIGN, a, b),
                Select(cond) => {
                    if eval_condition(cond, &state.apsr) {
                        a
                    } else {
                        b
                    }
                }
                MaxNum | MinNum => fp::max_min_num(f, a, b, op == MinNum),
            };
            Some((dd, value))
        }
        Imm { dd, imm } => Some((dd, expand(imm))),
        Mov { dd, dm } => Some((dd, read(s, dm))),
        Abs { dd, dm } => Some((dd, read(s, dm) & !SIGN)),
        Neg { dd, dm } => Some((dd, read(s, dm) ^ SIGN)),
        Sqrt { dd, dm } => Some((dd, fp::sqrt(f, read(s, dm)))),
        Compare { dd, dm, signaling } => {
            let nzcv = fp::compare(f, read(s, dd), dm.map_or(0, |r| read(s, r)), signaling);
            *f = (*f & 0x0fff_ffff) | (nzcv << 28);
            None
        }
        Round {
            dd,
            dm,
            mode,
            exact,
        } => Some((
            dd,
            fp::round_int(f, read(s, dm), resolve(mode, state), exact),
        )),
        FromSingle { dd, sm } => Some((dd, fp::f32_to_f64(f, s[sm as usize]))),
        ToSingle { sd, dm } => {
            state.s[sd as usize] = fp::f64_to_f32(f, read(s, dm));
            None
        }
        FromHalf { dd, sm, top } => {
            let half = s[sm as usize] >> (16 * u32::from(top));
            Some((dd, fp::f16_to_f64(f, half as u16)))
        }
        ToHalf { sd, dm, top } => {
            let shift = 16 * u32::from(top);
            let v = fp::f64_to_f16(f, read(s, dm)) as u32;
            state.s[sd as usize] = (s[sd as usize] & !(0xffff << shift)) | (v << shift);
            None
        }
        FromInt { dd, sm, unsigned } => Some((
            dd,
            fp::fixed_to_fp(
                f,
                s[sm as usize],
                0,
                32,
                unsigned,
                Rounding::from_fpscr(state.fpscr),
            ),
        )),
        ToInt {
            sd,
            dm,
            unsigned,
            mode,
        } => {
            state.s[sd as usize] =
                fp::to_fixed(f, read(s, dm), 0, 32, unsigned, resolve(mode, state));
            None
        }
        Fixed {
            dd,
            to_fixed,
            unsigned,
            size,
            fbits,
        } => {
            let v = read(s, dd);
            let value = if to_fixed {
                let bits = fp::to_fixed(f, v, fbits, size, unsigned, Rounding::Zero);
                if unsigned {
                    bits as u64
                } else {
                    bits as i32 as u64
                }
            } else {
                fp::fixed_to_fp(f, v as u32, fbits, size, unsigned, Rounding::TiesEven)
            };
            Some((dd, value))
        }
    };
    if let Some((dd, v)) = result {
        let i = dd as usize * 2;
        state.s[i] = v as u32;
        state.s[i + 1] = (v >> 32) as u32;
    }
    state.fpscr = flags;
    true
}
