//! Independent reference model of the Armv8-M single- and double-precision FP
//! pseudocode (DDI0553, "Floating-point pseudocode"): FPUnpack, FPRound,
//! FPProcessNaN(s), FPAdd/FPSub/FPMul/FPDiv/FPSqrt/FPMulAdd, FPCompare,
//! FPToFixed/FixedToFP, FPRoundInt, FPConvert (half, single, double, incl. AHP)
//! and FPMaxNum/FPMinNum — including FPSCR.RMode / FZ / DN / AHP and the
//! cumulative exception flags (M-profile: no trap enables, so
//! FPProcessException just sets the flag).
//!
//! Deliberately written without the emulator's soft-float: every "real" of
//! the pseudocode is an exact arbitrary-precision rational (`num-bigint`),
//! or the square root of one, and FPRound is transcribed literally
//! (exponent, mantissa, `int_mant = RoundDown(mantissa * 2^F)`, `error`).

#![allow(dead_code)]

use num_bigint::{BigInt, BigUint, Sign};
use std::cmp::Ordering;

pub const IOC: u32 = 1 << 0;
pub const DZC: u32 = 1 << 1;
pub const OFC: u32 = 1 << 2;
pub const UFC: u32 = 1 << 3;
pub const IXC: u32 = 1 << 4;
pub const IDC: u32 = 1 << 7;
pub const FZ: u32 = 1 << 24;
pub const DN: u32 = 1 << 25;
pub const AHP: u32 = 1 << 26;
pub const DEFAULT_NAN: u32 = 0x7FC0_0000;

/// FPRounding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rnd {
    TieEven,
    PosInf,
    NegInf,
    Zero,
    TieAway,
}

pub const ALL_RMODES: [u32; 4] = [0, 1, 2, 3];

/// FPDecodeRM-style: FPSCR.RMode (bits 23:22) → FPRounding.
pub fn fpscr_rnd(fpscr: u32) -> Rnd {
    match (fpscr >> 22) & 3 {
        0 => Rnd::TieEven,
        1 => Rnd::PosInf,
        2 => Rnd::NegInf,
        _ => Rnd::Zero,
    }
}

// ---------------------------------------------------------------------------
// Exact reals
// ---------------------------------------------------------------------------

/// An exact real: `num / den` (den > 0) or `+sqrt(num / den)`.
#[derive(Debug, Clone)]
pub enum Real {
    Rat(BigInt, BigUint),
    Sqrt(BigUint, BigUint),
}

/// Error of `x - RoundDown(x)` relative to one half.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Err {
    Zero,
    Lt,
    Half,
    Gt,
}

fn pow2(k: u32) -> BigUint {
    BigUint::from(1u8) << k
}

impl Real {
    pub fn zero() -> Real {
        Real::Rat(BigInt::from(0), BigUint::from(1u8))
    }

    pub fn int(v: i128) -> Real {
        Real::Rat(BigInt::from(v), BigUint::from(1u8))
    }

    /// `m * 2^e`.
    pub fn dyadic(neg: bool, m: u64, e: i32) -> Real {
        let mut n = BigInt::from(m);
        if neg {
            n = -n;
        }
        if e >= 0 {
            Real::Rat(n << e as u32, BigUint::from(1u8))
        } else {
            Real::Rat(n, pow2((-e) as u32))
        }
    }

    fn rat(&self) -> (&BigInt, &BigUint) {
        match self {
            Real::Rat(n, d) => (n, d),
            Real::Sqrt(..) => panic!("rational op on a square root"),
        }
    }

    pub fn is_zero(&self) -> bool {
        match self {
            Real::Rat(n, _) => n.sign() == Sign::NoSign,
            Real::Sqrt(n, _) => *n == BigUint::from(0u8),
        }
    }

    pub fn is_neg(&self) -> bool {
        matches!(self, Real::Rat(n, _) if n.sign() == Sign::Minus)
    }

    pub fn neg(&self) -> Real {
        let (n, d) = self.rat();
        Real::Rat(-n.clone(), d.clone())
    }

    pub fn add(&self, o: &Real) -> Real {
        let (a, b) = self.rat();
        let (c, d) = o.rat();
        let num = a * BigInt::from(d.clone()) + c * BigInt::from(b.clone());
        Real::Rat(num, b * d)
    }

    pub fn sub(&self, o: &Real) -> Real {
        self.add(&o.neg())
    }

    pub fn mul(&self, o: &Real) -> Real {
        let (a, b) = self.rat();
        let (c, d) = o.rat();
        Real::Rat(a * c, b * d)
    }

    pub fn div(&self, o: &Real) -> Real {
        let (a, b) = self.rat();
        let (c, d) = o.rat();
        let mut num = a * BigInt::from(d.clone());
        let den = BigInt::from(b.clone()) * c;
        if den.sign() == Sign::Minus {
            num = -num;
        }
        Real::Rat(num, den.magnitude().clone())
    }

    pub fn sqrt(&self) -> Real {
        let (a, b) = self.rat();
        assert!(a.sign() != Sign::Minus);
        Real::Sqrt(a.magnitude().clone(), b.clone())
    }

    /// `|self| * 2^k` as `(RoundDown, error class)`.
    fn scaled(&self, k: i64) -> (BigUint, Err) {
        match self {
            Real::Rat(n, d) => {
                let mut n = n.magnitude().clone();
                let mut d = d.clone();
                if k >= 0 {
                    n <<= k as u64;
                } else {
                    d <<= (-k) as u64;
                }
                let q = &n / &d;
                let r = &n % &d;
                let two_r: BigUint = &r << 1u32;
                let e = if r == BigUint::from(0u8) {
                    Err::Zero
                } else {
                    match two_r.cmp(&d) {
                        Ordering::Less => Err::Lt,
                        Ordering::Equal => Err::Half,
                        Ordering::Greater => Err::Gt,
                    }
                };
                (q, e)
            }
            Real::Sqrt(n, d) => {
                // sqrt(n/d) * 2^k = sqrt(n * 4^k / d).
                let mut n = n.clone();
                let mut d = d.clone();
                if k >= 0 {
                    n <<= 2 * k as u64;
                } else {
                    d <<= 2 * (-k) as u64;
                }
                let q = (&n / &d).sqrt();
                // sqrt(x) == q  <=>  n == q^2 d.
                let q2d = &q * &q * &d;
                let e = if q2d == n {
                    Err::Zero
                } else {
                    // compare sqrt(x) with q + 1/2  <=>  4n vs (2q+1)^2 d.
                    let t: BigUint = (&q << 1u32) + 1u32;
                    let rhs = &t * &t * &d;
                    let lhs: BigUint = &n << 2u32;
                    match lhs.cmp(&rhs) {
                        Ordering::Less => Err::Lt,
                        Ordering::Equal => Err::Half,
                        Ordering::Greater => Err::Gt,
                    }
                };
                (q, e)
            }
        }
    }

    /// Largest `e` with `2^e <= |self|` (self != 0).
    fn floor_log2(&self) -> i64 {
        match self {
            Real::Rat(n, d) => {
                let n = n.magnitude();
                let mut e = n.bits() as i64 - d.bits() as i64;
                // Check 2^e <= n/d, i.e. d*2^e <= n.
                let le = |e: i64| {
                    if e >= 0 {
                        (d << e as u64) <= *n
                    } else {
                        *d <= (n << (-e) as u64)
                    }
                };
                while !le(e) {
                    e -= 1;
                }
                while le(e + 1) {
                    e += 1;
                }
                e
            }
            Real::Sqrt(n, d) => {
                let x = Real::Rat(BigInt::from(n.clone()), d.clone());
                x.floor_log2().div_euclid(2)
            }
        }
    }

    /// Exact comparison of two rationals.
    pub fn cmp(&self, o: &Real) -> Ordering {
        let diff = self.sub(o);
        let (n, _) = diff.rat();
        match n.sign() {
            Sign::Minus => Ordering::Less,
            Sign::NoSign => Ordering::Equal,
            Sign::Plus => Ordering::Greater,
        }
    }
}

// ---------------------------------------------------------------------------
// FPUnpack / NaN processing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ty {
    Zero,
    Nonzero,
    Infinity,
    QNaN,
    SNaN,
}

fn exc(fpscr: &mut u32, flag: u32) {
    *fpscr |= flag;
}

#[derive(Clone, Copy)]
struct Format {
    e: u32,
    f: u32,
}
const HALF: Format = Format { e: 5, f: 10 };
const SINGLE: Format = Format { e: 8, f: 23 };
const DOUBLE: Format = Format { e: 11, f: 52 };

fn is_nan(t: Ty) -> bool {
    matches!(t, Ty::QNaN | Ty::SNaN)
}

impl Format {
    fn width(self) -> u32 {
        1 + self.e + self.f
    }

    fn min_exp(self) -> i32 {
        2 - (1 << (self.e - 1))
    }

    fn zero(self, neg: bool) -> u64 {
        (neg as u64) << (self.width() - 1)
    }

    fn inf(self, neg: bool) -> u64 {
        self.zero(neg) | (((1 << self.e) - 1) << self.f)
    }

    fn quiet(self) -> u64 {
        1 << (self.f - 1)
    }

    fn default_nan(self) -> u64 {
        self.inf(false) | self.quiet()
    }

    fn unpack(self, fpscr: &mut u32, x: u64) -> (Ty, bool, Real) {
        let sign = x >> (self.width() - 1) != 0;
        let max = (1 << self.e) - 1;
        let exp = (x >> self.f) & max;
        let hidden = 1 << self.f;
        let frac = x & (hidden - 1);
        let scale = self.min_exp() - self.f as i32;
        if exp == 0 {
            if frac == 0 || (self.width() != 16 && *fpscr & FZ != 0) {
                if frac != 0 {
                    exc(fpscr, IDC);
                }
                (Ty::Zero, sign, Real::zero())
            } else {
                (Ty::Nonzero, sign, Real::dyadic(sign, frac, scale))
            }
        } else if exp == max && (self.width() != 16 || *fpscr & AHP == 0) {
            let ty = if frac == 0 {
                Ty::Infinity
            } else if frac & self.quiet() != 0 {
                Ty::QNaN
            } else {
                Ty::SNaN
            };
            (ty, sign, Real::zero())
        } else {
            (
                Ty::Nonzero,
                sign,
                Real::dyadic(sign, hidden | frac, scale + exp as i32 - 1),
            )
        }
    }

    fn process_nan(self, fpscr: &mut u32, ty: Ty, op: u64) -> u64 {
        let mut r = op;
        if ty == Ty::SNaN {
            r |= self.quiet();
            exc(fpscr, IOC);
        }
        if *fpscr & DN != 0 {
            self.default_nan()
        } else {
            r
        }
    }

    fn process_nans(self, fpscr: &mut u32, t1: Ty, t2: Ty, op1: u64, op2: u64) -> Option<u64> {
        if t1 == Ty::SNaN {
            Some(self.process_nan(fpscr, t1, op1))
        } else if t2 == Ty::SNaN {
            Some(self.process_nan(fpscr, t2, op2))
        } else if t1 == Ty::QNaN {
            Some(self.process_nan(fpscr, t1, op1))
        } else if t2 == Ty::QNaN {
            Some(self.process_nan(fpscr, t2, op2))
        } else {
            None
        }
    }

    fn process_nans3(self, fpscr: &mut u32, t: [Ty; 3], op: [u64; 3]) -> Option<u64> {
        for kind in [Ty::SNaN, Ty::QNaN] {
            for i in 0..3 {
                if t[i] == kind {
                    return Some(self.process_nan(fpscr, t[i], op[i]));
                }
            }
        }
        None
    }

    // ---------------------------------------------------------------------------
    // FPRound
    // ---------------------------------------------------------------------------

    fn round(self, fpscr: &mut u32, value: &Real, neg: bool, rnd: Rnd) -> u64 {
        assert!(!value.is_zero());
        let (min_exp, e_bits, f_bits, n) = (self.min_exp() as i64, self.e, self.f, self.width());
        let sign = neg as u64;
        let exponent = value.floor_log2();
        if *fpscr & FZ != 0 && n != 16 && exponent < min_exp {
            exc(fpscr, UFC);
            return sign << (n - 1);
        }
        let mut biased_exp = (exponent - min_exp + 1).max(0);
        // mantissa * 2^F where mantissa = |value| / 2^max(exponent, min_exp).
        let k = f_bits as i64 - exponent.max(min_exp);
        let (int_mant, error) = value.scaled(k);
        let mut int_mant: u64 = int_mant.try_into().expect("mantissa fits");
        if biased_exp == 0 && error != Err::Zero {
            exc(fpscr, UFC);
        }
        let odd = int_mant & 1 == 1;
        let (round_up, overflow_to_inf) = match rnd {
            Rnd::TieEven => (error == Err::Gt || (error == Err::Half && odd), true),
            Rnd::TieAway => (matches!(error, Err::Gt | Err::Half), true),
            Rnd::PosInf => (error != Err::Zero && !neg, !neg),
            Rnd::NegInf => (error != Err::Zero && neg, neg),
            Rnd::Zero => (false, false),
        };
        let mut inexact = error != Err::Zero;
        if round_up {
            int_mant += 1;
            if int_mant == 1 << f_bits {
                biased_exp = 1;
            }
            if int_mant == 1 << (f_bits + 1) {
                biased_exp += 1;
                int_mant >>= 1;
            }
        }
        let result;
        if n != 16 || *fpscr & AHP == 0 {
            if biased_exp >= (1 << e_bits) - 1 {
                let inf = ((1u64 << e_bits) - 1) << f_bits;
                result = (sign << (n - 1)) | if overflow_to_inf { inf } else { inf - 1 };
                exc(fpscr, OFC);
                inexact = true;
            } else {
                result = (sign << (n - 1))
                    | ((biased_exp as u64) << f_bits)
                    | (int_mant & ((1 << f_bits) - 1));
            }
        } else if biased_exp >= 1 << e_bits {
            result = (sign << (n - 1)) | ((1 << (n - 1)) - 1);
            exc(fpscr, IOC);
            inexact = false;
        } else {
            result = (sign << (n - 1))
                | ((biased_exp as u64) << f_bits)
                | (int_mant & ((1 << f_bits) - 1));
        }
        if inexact {
            exc(fpscr, IXC);
        }
        result
    }

    fn round_fpscr(self, fpscr: &mut u32, value: &Real) -> u64 {
        let r = fpscr_rnd(*fpscr);
        self.round(fpscr, value, value.is_neg(), r)
    }

    fn addsub(self, fpscr: &mut u32, op1: u64, op2: u64, sub: bool) -> u64 {
        let (t1, s1, v1) = self.unpack(fpscr, op1);
        let (t2, s2, v2) = self.unpack(fpscr, op2);
        if let Some(r) = self.process_nans(fpscr, t1, t2, op1, op2) {
            return r;
        }
        // FPSub == FPAdd with op2's sign inverted (for everything but NaNs).
        let s2 = s2 ^ sub;
        let v2 = if sub { v2.neg() } else { v2 };
        let (inf1, inf2) = (t1 == Ty::Infinity, t2 == Ty::Infinity);
        let (zero1, zero2) = (t1 == Ty::Zero, t2 == Ty::Zero);
        if inf1 && inf2 && s1 != s2 {
            exc(fpscr, IOC);
            self.default_nan()
        } else if (inf1 && !s1) || (inf2 && !s2) {
            self.inf(false)
        } else if (inf1 && s1) || (inf2 && s2) {
            self.inf(true)
        } else if zero1 && zero2 && s1 == s2 {
            self.zero(s1)
        } else {
            let r = v1.add(&v2);
            if r.is_zero() {
                self.zero(exact_zero_sign(*fpscr))
            } else {
                self.round_fpscr(fpscr, &r)
            }
        }
    }

    fn mul(self, fpscr: &mut u32, op1: u64, op2: u64) -> u64 {
        let (t1, s1, v1) = self.unpack(fpscr, op1);
        let (t2, s2, v2) = self.unpack(fpscr, op2);
        if let Some(r) = self.process_nans(fpscr, t1, t2, op1, op2) {
            return r;
        }
        let (inf1, inf2) = (t1 == Ty::Infinity, t2 == Ty::Infinity);
        let (zero1, zero2) = (t1 == Ty::Zero, t2 == Ty::Zero);
        if (inf1 && zero2) || (zero1 && inf2) {
            exc(fpscr, IOC);
            self.default_nan()
        } else if inf1 || inf2 {
            self.inf(s1 ^ s2)
        } else if zero1 || zero2 {
            self.zero(s1 ^ s2)
        } else {
            self.round_fpscr(fpscr, &v1.mul(&v2))
        }
    }

    fn div(self, fpscr: &mut u32, op1: u64, op2: u64) -> u64 {
        let (t1, s1, v1) = self.unpack(fpscr, op1);
        let (t2, s2, v2) = self.unpack(fpscr, op2);
        if let Some(r) = self.process_nans(fpscr, t1, t2, op1, op2) {
            return r;
        }
        let (inf1, inf2) = (t1 == Ty::Infinity, t2 == Ty::Infinity);
        let (zero1, zero2) = (t1 == Ty::Zero, t2 == Ty::Zero);
        if (inf1 && inf2) || (zero1 && zero2) {
            exc(fpscr, IOC);
            self.default_nan()
        } else if inf1 || zero2 {
            if !inf1 {
                exc(fpscr, DZC);
            }
            self.inf(s1 ^ s2)
        } else if zero1 || inf2 {
            self.zero(s1 ^ s2)
        } else {
            self.round_fpscr(fpscr, &v1.div(&v2))
        }
    }

    fn sqrt(self, fpscr: &mut u32, op: u64) -> u64 {
        let (t, s, v) = self.unpack(fpscr, op);
        if is_nan(t) {
            self.process_nan(fpscr, t, op)
        } else if t == Ty::Zero {
            self.zero(s)
        } else if t == Ty::Infinity && !s {
            self.inf(false)
        } else if s {
            exc(fpscr, IOC);
            self.default_nan()
        } else {
            let r = fpscr_rnd(*fpscr);
            self.round(fpscr, &v.sqrt(), false, r)
        }
    }

    /// FPMulAdd(addend, op1, op2) = addend + op1 * op2, one rounding.
    fn mul_add(self, fpscr: &mut u32, addend: u64, op1: u64, op2: u64) -> u64 {
        let (ta, sa, va) = self.unpack(fpscr, addend);
        let (t1, s1, v1) = self.unpack(fpscr, op1);
        let (t2, s2, v2) = self.unpack(fpscr, op2);
        let (inf1, inf2) = (t1 == Ty::Infinity, t2 == Ty::Infinity);
        let (zero1, zero2) = (t1 == Ty::Zero, t2 == Ty::Zero);
        let nan = self.process_nans3(fpscr, [ta, t1, t2], [addend, op1, op2]);
        if ta == Ty::QNaN && ((inf1 && zero2) || (zero1 && inf2)) {
            exc(fpscr, IOC);
            return self.default_nan();
        }
        if let Some(r) = nan {
            return r;
        }
        let (infa, zeroa) = (ta == Ty::Infinity, ta == Ty::Zero);
        let sp = s1 ^ s2;
        let infp = inf1 || inf2;
        let zerop = zero1 || zero2;
        if (inf1 && zero2) || (zero1 && inf2) || (infa && infp && sa != sp) {
            exc(fpscr, IOC);
            self.default_nan()
        } else if (infa && !sa) || (infp && !sp) {
            self.inf(false)
        } else if (infa && sa) || (infp && sp) {
            self.inf(true)
        } else if zeroa && zerop && sa == sp {
            self.zero(sa)
        } else {
            let r = va.add(&v1.mul(&v2));
            if r.is_zero() {
                self.zero(exact_zero_sign(*fpscr))
            } else {
                self.round_fpscr(fpscr, &r)
            }
        }
    }

    /// FPCompare → NZCV nibble.
    fn compare(self, fpscr: &mut u32, op1: u64, op2: u64, quiet_nan_exc: bool) -> u32 {
        let (t1, s1, v1) = self.unpack(fpscr, op1);
        let (t2, s2, v2) = self.unpack(fpscr, op2);
        if is_nan(t1) || is_nan(t2) {
            if t1 == Ty::SNaN || t2 == Ty::SNaN || quiet_nan_exc {
                exc(fpscr, IOC);
            }
            return 0b0011;
        }
        // Infinities: FPUnpack value is +-2^1000000; compare by sign then.
        let key = |t: Ty, s: bool, v: &Real| -> (i8, Real) {
            if t == Ty::Infinity {
                (if s { -1 } else { 1 }, Real::zero())
            } else {
                (0, v.clone())
            }
        };
        let (k1, r1) = key(t1, s1, &v1);
        let (k2, r2) = key(t2, s2, &v2);
        let ord = k1.cmp(&k2).then_with(|| r1.cmp(&r2));
        match ord {
            Ordering::Equal => 0b0110,
            Ordering::Less => 0b1000,
            Ordering::Greater => 0b0010,
        }
    }

    // ---------------------------------------------------------------------------
    // Conversions
    // ---------------------------------------------------------------------------

    /// FPToFixed(op, M = size, fbits, unsigned, rounding), then extended to 32
    /// bits the way VCVT writes it (zero- or sign-extension of the M-bit
    /// result).
    fn to_fixed(
        self,
        fpscr: &mut u32,
        op: u64,
        fbits: u32,
        size: u32,
        unsigned: bool,
        rnd: Rnd,
    ) -> u32 {
        let (t, s, v) = self.unpack(fpscr, op);
        if is_nan(t) {
            exc(fpscr, IOC);
        }
        let value = if t == Ty::Infinity {
            // 2^1000000 stands in for infinity: any huge value saturates.
            Real::dyadic(s, 1, 200)
        } else {
            v
        };
        let scaled = value.mul(&Real::dyadic(false, 1, fbits as i32));
        let (int_result, inexact) = round_to_int(&scaled, rnd);
        let (lo, hi): (i128, i128) = if unsigned {
            (0, (1i128 << size) - 1)
        } else {
            (-(1i128 << (size - 1)), (1i128 << (size - 1)) - 1)
        };
        let (sat, overflow) = if int_result < BigInt::from(lo) {
            (lo, true)
        } else if int_result > BigInt::from(hi) {
            (hi, true)
        } else {
            (i128::try_from(int_result).unwrap(), false)
        };
        if overflow {
            exc(fpscr, IOC);
        } else if inexact {
            exc(fpscr, IXC);
        }
        sat as i32 as u32
    }

    /// FixedToFP(operand<size-1:0>, N, fbits, unsigned, rounding).
    fn fixed_to_fp(
        self,
        fpscr: &mut u32,
        operand: u32,
        fbits: u32,
        size: u32,
        unsigned: bool,
        rnd: Rnd,
    ) -> u64 {
        let raw = if size == 32 {
            operand
        } else {
            operand & 0xFFFF
        };
        let int: i128 = match (size, unsigned) {
            (16, true) => raw as u16 as i128,
            (16, false) => raw as u16 as i16 as i128,
            (_, true) => raw as i128,
            (_, false) => raw as i32 as i128,
        };
        let v = Real::int(int).mul(&Real::dyadic(false, 1, -(fbits as i32)));
        if v.is_zero() {
            return 0;
        }
        self.round(fpscr, &v, v.is_neg(), rnd)
    }

    /// FPRoundInt(op, rounding, exact).
    fn round_int(self, fpscr: &mut u32, op: u64, rnd: Rnd, exact: bool) -> u64 {
        let (t, s, v) = self.unpack(fpscr, op);
        match t {
            Ty::QNaN | Ty::SNaN => self.process_nan(fpscr, t, op),
            Ty::Infinity => self.inf(s),
            Ty::Zero => self.zero(s),
            Ty::Nonzero => {
                let (int_result, inexact) = round_to_int(&v, rnd);
                let result = if int_result.sign() == Sign::NoSign {
                    self.zero(s)
                } else {
                    let r = Real::Rat(int_result, BigUint::from(1u8));
                    let rm = fpscr_rnd(*fpscr);
                    self.round(fpscr, &r, s, rm)
                };
                if inexact && exact {
                    exc(fpscr, IXC);
                }
                result
            }
        }
    }

    /// FPMax / FPMin.
    fn max_min(self, fpscr: &mut u32, op1: u64, op2: u64, min: bool) -> u64 {
        let (t1, s1, v1) = self.unpack(fpscr, op1);
        let (t2, s2, v2) = self.unpack(fpscr, op2);
        if let Some(r) = self.process_nans(fpscr, t1, t2, op1, op2) {
            return r;
        }
        let key = |t: Ty, s: bool, v: &Real| -> (i8, Real) {
            if t == Ty::Infinity {
                (if s { -1 } else { 1 }, Real::zero())
            } else {
                (0, v.clone())
            }
        };
        let (k1, r1) = key(t1, s1, &v1);
        let (k2, r2) = key(t2, s2, &v2);
        let gt = k1.cmp(&k2).then_with(|| r1.cmp(&r2)) == Ordering::Greater;
        let lt = k1.cmp(&k2).then_with(|| r1.cmp(&r2)) == Ordering::Less;
        let pick1 = if min { lt } else { gt };
        let (t, s, v) = if pick1 { (t1, s1, v1) } else { (t2, s2, v2) };
        match t {
            Ty::Infinity => self.inf(s),
            Ty::Zero => {
                let s = if min { s1 || s2 } else { s1 && s2 };
                self.zero(s)
            }
            _ => {
                let r = fpscr_rnd(*fpscr);
                self.round(fpscr, &v, s, r)
            }
        }
    }

    /// FPMaxNum / FPMinNum: a lone quiet NaN is replaced by the infinity that
    /// loses the comparison.
    fn max_min_num(self, fpscr: &mut u32, op1: u64, op2: u64, min: bool) -> u64 {
        let qnan = |x: u64| x & (self.zero(true) - 1) >= self.default_nan();
        let loser = if min { self.inf(false) } else { self.inf(true) };
        let (mut a, mut b) = (op1, op2);
        if qnan(a) && !qnan(b) {
            a = loser;
        } else if !qnan(a) && qnan(b) {
            b = loser;
        }
        self.max_min(fpscr, a, b, min)
    }

    fn convert(self, fpscr: &mut u32, op: u64, dst: Format) -> u64 {
        let (ty, sign, v) = self.unpack(fpscr, op);
        let ahp = dst.width() == 16 && *fpscr & AHP != 0;
        match ty {
            Ty::SNaN | Ty::QNaN => {
                if ty == Ty::SNaN || ahp {
                    exc(fpscr, IOC);
                }
                if ahp {
                    dst.zero(sign)
                } else if *fpscr & DN != 0 {
                    dst.default_nan()
                } else {
                    // FPConvertNaN aligns the payload at the high end of the fraction.
                    let payload = (op & (self.quiet() - 1)) << (52 - self.f);
                    dst.inf(sign) | dst.quiet() | (payload >> (52 - dst.f))
                }
            }
            Ty::Infinity if ahp => {
                exc(fpscr, IOC);
                dst.zero(sign) | 0x7fff
            }
            Ty::Infinity => dst.inf(sign),
            Ty::Zero => dst.zero(sign),
            Ty::Nonzero => dst.round(fpscr, &v, sign, fpscr_rnd(*fpscr)),
        }
    }
}

pub fn unpack32(fpscr: &mut u32, x: u32) -> (Ty, bool, Real) {
    SINGLE.unpack(fpscr, x.into())
}

pub fn unpack16(fpscr: &mut u32, x: u16) -> (Ty, bool, Real) {
    HALF.unpack(fpscr, x.into())
}

pub fn process_nan(fpscr: &mut u32, ty: Ty, op: u32) -> u32 {
    SINGLE.process_nan(fpscr, ty, op.into()) as u32
}

pub fn round(fpscr: &mut u32, value: &Real, neg: bool, n: u32, rnd: Rnd) -> u32 {
    let fmt = if n == 16 { HALF } else { SINGLE };
    fmt.round(fpscr, value, neg, rnd) as u32
}

/// Sign of an exact-zero sum: '1' only in round towards minus infinity.
fn exact_zero_sign(fpscr: u32) -> bool {
    fpscr_rnd(fpscr) == Rnd::NegInf
}

// ---------------------------------------------------------------------------
// Arithmetic
// ---------------------------------------------------------------------------

pub fn neg(x: u32) -> u32 {
    x ^ 0x8000_0000
}

pub fn abs(x: u32) -> u32 {
    x & 0x7FFF_FFFF
}

/// Integer rounding step shared by FPToFixed / FPRoundInt:
/// `(RoundDown(value), error)` then the `round_up` decision.
fn round_to_int(value: &Real, rnd: Rnd) -> (BigInt, bool) {
    let (mag, e) = value.scaled(0);
    let neg = value.is_neg();
    // RoundDown of a negative value: -(mag) or -(mag + 1); error mirrors.
    let (int_result, error) = if !neg || e == Err::Zero {
        let v = BigInt::from(mag);
        (if neg { -v } else { v }, e)
    } else {
        let v: BigInt = -(BigInt::from(mag) + 1u32);
        let e = match e {
            Err::Lt => Err::Gt,
            Err::Gt => Err::Lt,
            other => other,
        };
        (v, e)
    };
    let odd = (&int_result % 2u32) != BigInt::from(0);
    let nonneg = int_result.sign() != Sign::Minus;
    let round_up = match rnd {
        Rnd::TieEven => error == Err::Gt || (error == Err::Half && odd),
        Rnd::PosInf => error != Err::Zero,
        Rnd::NegInf => false,
        Rnd::Zero => error != Err::Zero && !nonneg,
        Rnd::TieAway => error == Err::Gt || (error == Err::Half && nonneg),
    };
    (
        if round_up { int_result + 1 } else { int_result },
        error != Err::Zero,
    )
}

pub fn add(fpscr: &mut u32, op1: u32, op2: u32) -> u32 {
    SINGLE.addsub(fpscr, op1.into(), op2.into(), false) as u32
}

pub fn sub(fpscr: &mut u32, op1: u32, op2: u32) -> u32 {
    SINGLE.addsub(fpscr, op1.into(), op2.into(), true) as u32
}

pub fn mul(fpscr: &mut u32, op1: u32, op2: u32) -> u32 {
    SINGLE.mul(fpscr, op1.into(), op2.into()) as u32
}

pub fn div(fpscr: &mut u32, op1: u32, op2: u32) -> u32 {
    SINGLE.div(fpscr, op1.into(), op2.into()) as u32
}

pub fn sqrt(fpscr: &mut u32, op: u32) -> u32 {
    SINGLE.sqrt(fpscr, op.into()) as u32
}

pub fn mul_add(fpscr: &mut u32, addend: u32, op1: u32, op2: u32) -> u32 {
    SINGLE.mul_add(fpscr, addend.into(), op1.into(), op2.into()) as u32
}

pub fn compare(fpscr: &mut u32, op1: u32, op2: u32, quiet_nan_exc: bool) -> u32 {
    SINGLE.compare(fpscr, op1.into(), op2.into(), quiet_nan_exc)
}

pub fn to_fixed(fpscr: &mut u32, op: u32, fbits: u32, size: u32, unsigned: bool, rnd: Rnd) -> u32 {
    SINGLE.to_fixed(fpscr, op.into(), fbits, size, unsigned, rnd)
}

pub fn fixed_to_fp(
    fpscr: &mut u32,
    operand: u32,
    fbits: u32,
    size: u32,
    unsigned: bool,
    rnd: Rnd,
) -> u32 {
    SINGLE.fixed_to_fp(fpscr, operand, fbits, size, unsigned, rnd) as u32
}

pub fn round_int(fpscr: &mut u32, op: u32, rnd: Rnd, exact: bool) -> u32 {
    SINGLE.round_int(fpscr, op.into(), rnd, exact) as u32
}

pub fn max_min_num(fpscr: &mut u32, op1: u32, op2: u32, min: bool) -> u32 {
    SINGLE.max_min_num(fpscr, op1.into(), op2.into(), min) as u32
}

pub fn add_64(fpscr: &mut u32, op1: u64, op2: u64) -> u64 {
    DOUBLE.addsub(fpscr, op1, op2, false)
}

pub fn sub_64(fpscr: &mut u32, op1: u64, op2: u64) -> u64 {
    DOUBLE.addsub(fpscr, op1, op2, true)
}

pub fn mul_64(fpscr: &mut u32, op1: u64, op2: u64) -> u64 {
    DOUBLE.mul(fpscr, op1, op2)
}

pub fn div_64(fpscr: &mut u32, op1: u64, op2: u64) -> u64 {
    DOUBLE.div(fpscr, op1, op2)
}

pub fn sqrt_64(fpscr: &mut u32, op: u64) -> u64 {
    DOUBLE.sqrt(fpscr, op)
}

pub fn mul_add_64(fpscr: &mut u32, addend: u64, op1: u64, op2: u64) -> u64 {
    DOUBLE.mul_add(fpscr, addend, op1, op2)
}

pub fn compare_64(fpscr: &mut u32, op1: u64, op2: u64, quiet_nan_exc: bool) -> u32 {
    DOUBLE.compare(fpscr, op1, op2, quiet_nan_exc)
}

pub fn to_fixed_64(
    fpscr: &mut u32,
    op: u64,
    fbits: u32,
    size: u32,
    unsigned: bool,
    rnd: Rnd,
) -> u32 {
    DOUBLE.to_fixed(fpscr, op, fbits, size, unsigned, rnd)
}

pub fn fixed_to_fp_64(
    fpscr: &mut u32,
    operand: u32,
    fbits: u32,
    size: u32,
    unsigned: bool,
    rnd: Rnd,
) -> u64 {
    DOUBLE.fixed_to_fp(fpscr, operand, fbits, size, unsigned, rnd)
}

pub fn round_int_64(fpscr: &mut u32, op: u64, rnd: Rnd, exact: bool) -> u64 {
    DOUBLE.round_int(fpscr, op, rnd, exact)
}

pub fn max_min_num_64(fpscr: &mut u32, op1: u64, op2: u64, min: bool) -> u64 {
    DOUBLE.max_min_num(fpscr, op1, op2, min)
}

pub fn f16_to_f32(fpscr: &mut u32, op: u16) -> u32 {
    HALF.convert(fpscr, op.into(), SINGLE) as u32
}

pub fn f16_to_f64(fpscr: &mut u32, op: u16) -> u64 {
    HALF.convert(fpscr, op.into(), DOUBLE)
}

pub fn f32_to_f16(fpscr: &mut u32, op: u32) -> u16 {
    SINGLE.convert(fpscr, op.into(), HALF) as u16
}

pub fn f32_to_f64(fpscr: &mut u32, op: u32) -> u64 {
    SINGLE.convert(fpscr, op.into(), DOUBLE)
}

pub fn f64_to_f16(fpscr: &mut u32, op: u64) -> u16 {
    DOUBLE.convert(fpscr, op, HALF) as u16
}

pub fn f64_to_f32(fpscr: &mut u32, op: u64) -> u32 {
    DOUBLE.convert(fpscr, op, SINGLE) as u32
}
