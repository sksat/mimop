//! DDI 0403E A6.4 / DDI 0553 C2.3. Only data processing depends on
//! double precision. Transfers use the shared D16 bank on SP profiles too.

use super::decode::{DecodedInsn, FpRounding};
use super::execute::eval_condition;
use super::fp::resolve;
use super::profile::MainlineProfile;
use super::softfp::Rounding;
use super::softfp64 as fp;
use super::state::CpuState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThreeOp {
    Mla,
    Mls,
    Nmla,
    Nmls,
    Nmul,
    Mul,
    Add,
    Sub,
    Div,
    Fma,
    Fms,
    Fnma,
    Fnms,
    Select(u8),
    MaxNum,
    MinNum,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fp64Insn {
    Three {
        op: ThreeOp,
        dd: u8,
        dn: u8,
        dm: u8,
    },
    Imm {
        dd: u8,
        imm: u8,
    },
    Mov {
        dd: u8,
        dm: u8,
    },
    Abs {
        dd: u8,
        dm: u8,
    },
    Neg {
        dd: u8,
        dm: u8,
    },
    Sqrt {
        dd: u8,
        dm: u8,
    },
    Compare {
        dd: u8,
        dm: Option<u8>,
        signaling: bool,
    },
    Round {
        dd: u8,
        dm: u8,
        mode: FpRounding,
        exact: bool,
    },
    FromSingle {
        dd: u8,
        sm: u8,
    },
    ToSingle {
        sd: u8,
        dm: u8,
    },
    FromHalf {
        dd: u8,
        sm: u8,
        top: bool,
    },
    ToHalf {
        sd: u8,
        dm: u8,
        top: bool,
    },
    FromInt {
        dd: u8,
        sm: u8,
        unsigned: bool,
    },
    ToInt {
        sd: u8,
        dm: u8,
        unsigned: bool,
        mode: FpRounding,
    },
    Fixed {
        dd: u8,
        to_fixed: bool,
        unsigned: bool,
        size: u8,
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
