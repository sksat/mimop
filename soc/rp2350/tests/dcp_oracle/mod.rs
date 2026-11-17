//! Independent binary64 / binary32 reference for the RP2350 DCP tests.
//!
//! Add / subtract are computed *exactly* on a fixed-width big integer (every
//! finite binary64 is an integer multiple of 2^-1074, and the largest needs
//! 2099 bits); multiplication exactly on `u128` (two 53-bit significands);
//! each result is then rounded once, nearest-even, by one format-generic
//! rounding routine. That is a different algorithm from the DCP datapath
//! model (aligned 64-bit mantissas with a sticky bit, Q60 product halves),
//! and it does not go through host float arithmetic, so it pins signed
//! zeros, NaN, overflow and the flush-to-zero policy on its own terms. The
//! integer conversions use host Rust `as` casts (saturating, NaN → 0,
//! truncating) on the flushed input, which is the DCP policy. The `host_*`
//! functions cross-check the exact paths against host `f64` / `f32` wherever
//! the DCP policies (FTZ, default NaN) cannot differ from IEEE.
//!
//! DCP policies mirrored here (datasheet §3.6.2.9 + emulator choices, all
//! HIL-unverified): subnormal inputs are zero (sign kept); a result whose
//! rounded biased exponent is < 1 becomes a zero with the result sign; every
//! NaN result is the default NaN (0x7FF8_0000_0000_0000 / 0x7FC0_0000);
//! integer conversions saturate and return 0 for NaN.

#![allow(dead_code)]

use std::cmp::Ordering;

pub const DEFAULT_NAN: u64 = 0x7FF8_0000_0000_0000;
pub const DEFAULT_NAN_F32: u32 = 0x7FC0_0000;
const SIGN: u64 = 1 << 63;
const INF: u64 = 0x7FF << 52;
const FRAC: u64 = (1 << 52) - 1;

/// A binary interchange format.
#[derive(Clone, Copy, Debug)]
pub struct Fmt {
    /// Significand precision (implicit bit included).
    p: u32,
    bias: i32,
    /// All-ones exponent field.
    emax: i32,
    nan: u64,
}

pub const F64: Fmt = Fmt {
    p: 53,
    bias: 1023,
    emax: 0x7FF,
    nan: DEFAULT_NAN,
};

pub const F32: Fmt = Fmt {
    p: 24,
    bias: 127,
    emax: 0xFF,
    nan: DEFAULT_NAN_F32 as u64,
};

impl Fmt {
    fn frac_bits(&self) -> u32 {
        self.p - 1
    }
    fn sign(&self) -> u64 {
        1 << (self.p - 1 + 32 - (self.emax as u32).leading_zeros())
    }
    fn signed(&self, neg: bool, mag: u64) -> u64 {
        if neg { self.sign() | mag } else { mag }
    }
    fn inf(&self) -> u64 {
        (self.emax as u64) << self.frac_bits()
    }
}

const WORDS: usize = 34; // 2176 bits > 2047 + 53 + 1

#[derive(Clone, Copy, PartialEq, Eq)]
struct Big([u64; WORDS]);

impl Big {
    const ZERO: Big = Big([0; WORDS]);

    /// `v << shift`.
    fn shl(v: u64, shift: u32) -> Big {
        let mut b = Big::ZERO;
        let (w, s) = ((shift / 64) as usize, shift % 64);
        b.0[w] = v << s;
        if s != 0 {
            b.0[w + 1] = v >> (64 - s);
        }
        b
    }

    fn add(&self, o: &Big) -> Big {
        let mut r = Big::ZERO;
        let mut carry = false;
        for i in 0..WORDS {
            let (s1, c1) = self.0[i].overflowing_add(o.0[i]);
            let (s2, c2) = s1.overflowing_add(carry as u64);
            r.0[i] = s2;
            carry = c1 || c2;
        }
        assert!(!carry);
        r
    }

    /// `self - o`, requires `self >= o`.
    fn sub(&self, o: &Big) -> Big {
        let mut r = Big::ZERO;
        let mut borrow = false;
        for i in 0..WORDS {
            let (d1, b1) = self.0[i].overflowing_sub(o.0[i]);
            let (d2, b2) = d1.overflowing_sub(borrow as u64);
            r.0[i] = d2;
            borrow = b1 || b2;
        }
        assert!(!borrow);
        r
    }

    fn cmp(&self, o: &Big) -> Ordering {
        for i in (0..WORDS).rev() {
            match self.0[i].cmp(&o.0[i]) {
                Ordering::Equal => continue,
                other => return other,
            }
        }
        Ordering::Equal
    }

    fn bit_len(&self) -> u32 {
        for i in (0..WORDS).rev() {
            if self.0[i] != 0 {
                return 64 * i as u32 + 64 - self.0[i].leading_zeros();
            }
        }
        0
    }

    fn bit(&self, i: u32) -> bool {
        self.0[(i / 64) as usize] >> (i % 64) & 1 != 0
    }

    fn any_below(&self, i: u32) -> bool {
        (0..i).any(|j| self.bit(j))
    }

    /// Bits `[lo, lo + 64)`.
    fn bits_from(&self, lo: u32) -> u64 {
        (0..64)
            .filter(|&j| lo + j < 64 * WORDS as u32 && self.bit(lo + j))
            .fold(0, |acc, j| acc | 1 << j)
    }
}

/// Round `(m + sticky·ε) · 2^e` (ε: a non-zero amount below m's lsb) to
/// `fmt`: nearest-even at the format precision with an unbounded exponent,
/// then overflow → Inf and a biased exponent < 1 → signed zero (FTZ, i.e.
/// tininess after rounding). `sticky` requires `m` to fill all 128 bits.
fn round_to(fmt: &Fmt, neg: bool, mut m: u128, sticky: bool, mut e: i32) -> u64 {
    if m == 0 {
        assert!(!sticky);
        return fmt.signed(neg, 0);
    }
    let lz = m.leading_zeros();
    assert!(!sticky || lz == 0, "sticky needs a full-width m");
    m <<= lz;
    e -= lz as i32;
    let p = fmt.p;
    let mut q = (m >> (128 - p)) as u64;
    let rest = m << p;
    let half = 1u128 << 127;
    if rest > half || (rest == half && (sticky || q & 1 == 1)) {
        q += 1;
    }
    // Leading bit of m is 2^(e + 127).
    let mut lead = e + 127;
    if q == 1 << p {
        q >>= 1;
        lead += 1;
    }
    let biased = lead + fmt.bias;
    if biased >= fmt.emax {
        fmt.signed(neg, fmt.inf())
    } else if biased < 1 {
        fmt.signed(neg, 0) // FTZ on output
    } else {
        fmt.signed(
            neg,
            (biased as u64) << fmt.frac_bits() | (q & ((1 << fmt.frac_bits()) - 1)),
        )
    }
}

/// Round an exact magnitude in units of 2^-1074.
fn round_big(fmt: &Fmt, neg: bool, mag: &Big) -> u64 {
    let n = mag.bit_len();
    if n <= 128 {
        let m = (mag.bits_from(64) as u128) << 64 | mag.bits_from(0) as u128;
        round_to(fmt, neg, m, false, -1074)
    } else {
        let lo = n - 128;
        let m = (mag.bits_from(lo + 64) as u128) << 64 | mag.bits_from(lo) as u128;
        round_to(fmt, neg, m, mag.any_below(lo), -1074 + lo as i32)
    }
}

/// Class of an operand after the input flush.
enum Val {
    Nan,
    Inf(bool),
    /// Finite: sign, significand (implicit bit included; 0 for zero) and
    /// the exponent of its lsb.
    Fin(bool, u64, i32),
}

fn unpack_fmt(fmt: &Fmt, bits: u64) -> Val {
    let fb = fmt.frac_bits();
    let neg = bits & fmt.sign() != 0;
    let exp = ((bits >> fb) as i32) & fmt.emax;
    let frac = bits & ((1 << fb) - 1);
    match exp {
        e if e == fmt.emax && frac != 0 => Val::Nan,
        e if e == fmt.emax => Val::Inf(neg),
        0 => Val::Fin(neg, 0, 0), // FTZ on input
        e => Val::Fin(neg, 1 << fb | frac, e - fmt.bias - fb as i32),
    }
}

fn big_of(m: u64, e: i32) -> Big {
    if m == 0 {
        Big::ZERO
    } else {
        Big::shl(m, (e + 1074) as u32)
    }
}

/// `a + b` (or `a - b` with `sub`) under the DCP policies, in `fmt`.
pub fn add_fmt(fmt: &Fmt, a: u64, b: u64, sub: bool) -> u64 {
    let b = if sub { b ^ fmt.sign() } else { b };
    match (unpack_fmt(fmt, a), unpack_fmt(fmt, b)) {
        (Val::Nan, _) | (_, Val::Nan) => fmt.nan,
        (Val::Inf(x), Val::Inf(y)) if x != y => fmt.nan,
        (Val::Inf(x), _) => fmt.signed(x, fmt.inf()),
        (_, Val::Inf(y)) => fmt.signed(y, fmt.inf()),
        (Val::Fin(xn, xm, xe), Val::Fin(yn, ym, ye)) => {
            let (x, y) = (big_of(xm, xe), big_of(ym, ye));
            if xm == 0 && ym == 0 {
                return fmt.signed(xn && yn, 0);
            }
            if xn == yn {
                round_big(fmt, xn, &x.add(&y))
            } else {
                match x.cmp(&y) {
                    Ordering::Equal => 0, // exact cancellation: +0 (RNE)
                    Ordering::Greater => round_big(fmt, xn, &x.sub(&y)),
                    Ordering::Less => round_big(fmt, yn, &y.sub(&x)),
                }
            }
        }
    }
}

/// binary64 `a + b` / `a - b`.
pub fn add(a: u64, b: u64, sub: bool) -> u64 {
    add_fmt(&F64, a, b, sub)
}

/// `a × b` under the DCP policies, in `fmt` (exact on `u128`).
pub fn mul_fmt(fmt: &Fmt, a: u64, b: u64) -> u64 {
    let neg = (a ^ b) & fmt.sign() != 0;
    match (unpack_fmt(fmt, a), unpack_fmt(fmt, b)) {
        (Val::Nan, _) | (_, Val::Nan) => fmt.nan,
        (Val::Inf(_), Val::Fin(_, 0, _)) | (Val::Fin(_, 0, _), Val::Inf(_)) => fmt.nan,
        (Val::Inf(_), _) | (_, Val::Inf(_)) => fmt.signed(neg, fmt.inf()),
        (Val::Fin(_, xm, xe), Val::Fin(_, ym, ye)) => {
            round_to(fmt, neg, xm as u128 * ym as u128, false, xe + ye)
        }
    }
}

/// binary64 `a × b`.
pub fn mul(a: u64, b: u64) -> u64 {
    mul_fmt(&F64, a, b)
}

/// binary32 `a ± b`.
pub fn fadd(a: u32, b: u32, sub: bool) -> u32 {
    add_fmt(&F32, a as u64, b as u64, sub) as u32
}

/// binary32 `a × b`.
pub fn fmul(a: u32, b: u32) -> u32 {
    mul_fmt(&F32, a as u64, b as u64) as u32
}

/// binary64 → binary32 (RNE, FTZ, default NaN).
pub fn d2f(a: u64) -> u32 {
    let r = match unpack_fmt(&F64, a) {
        Val::Nan => F32.nan,
        Val::Inf(n) => F32.signed(n, F32.inf()),
        Val::Fin(n, m, e) => round_to(&F32, n, m as u128, false, e),
    };
    r as u32
}

/// binary32 → binary64 (exact; FTZ on input, default NaN).
pub fn f2d(a: u32) -> u64 {
    match unpack_fmt(&F32, a as u64) {
        Val::Nan => DEFAULT_NAN,
        Val::Inf(n) => F64.signed(n, F64.inf()),
        Val::Fin(n, m, e) => round_to(&F64, n, m as u128, false, e),
    }
}

fn flush_input(bits: u64) -> f64 {
    if (bits >> 52) & 0x7FF == 0 {
        f64::from_bits(bits & SIGN)
    } else {
        f64::from_bits(bits)
    }
}

fn flush_input_f32(bits: u32) -> f32 {
    if (bits >> 23) & 0xFF == 0 {
        f32::from_bits(bits & 1 << 31)
    } else {
        f32::from_bits(bits)
    }
}

/// Integer conversions of a binary64: `(signed, unsigned)`, truncating or
/// rounding to nearest-even; saturating, NaN → 0 (Rust `as`).
pub fn d2int(a: u64, round: bool) -> (i32, u32) {
    let x = flush_input(a);
    let x = if round { x.round_ties_even() } else { x };
    (x as i32, x as u32)
}

/// SDK `double2int` (towards -Inf): `floor`, saturating, NaN → 0.
pub fn d2int_floor(a: u64) -> i32 {
    flush_input(a).floor() as i32
}

/// Integer conversions of a binary32 (as [`d2int`]).
pub fn f2int(a: u32, round: bool) -> (i32, u32) {
    let x = flush_input_f32(a);
    let x = if round { x.round_ties_even() } else { x };
    (x as i32, x as u32)
}

/// SDK `float2int` (towards -Inf).
pub fn f2int_floor(a: u32) -> i32 {
    flush_input_f32(a).floor() as i32
}

/// int32 / uint32 → binary64 (exact) and binary32 (RNE) — host casts are
/// IEEE conversions and no FTZ / NaN policy can apply.
pub fn i2d(i: i32) -> u64 {
    (i as f64).to_bits()
}
pub fn u2d(u: u32) -> u64 {
    (u as f64).to_bits()
}
pub fn i2f(i: i32) -> u32 {
    (i as f32).to_bits()
}
pub fn u2f(u: u32) -> u32 {
    (u as f32).to_bits()
}

/// Ordered comparison after the input flush (`None` = unordered).
pub fn cmp(a: u64, b: u64) -> Option<Ordering> {
    flush_input(a).partial_cmp(&flush_input(b))
}

/// binary32 comparison after the input flush.
pub fn fcmp(a: u32, b: u32) -> Option<Ordering> {
    flush_input_f32(a).partial_cmp(&flush_input_f32(b))
}

/// `dclassify` nibble: sign, zero, inf, NaN (bits 3..0).
pub fn classify(a: u64) -> u32 {
    let sign = (a >> 63) as u32;
    let exp = (a >> 52) & 0x7FF;
    let frac = a & FRAC;
    let class = match (exp, frac) {
        (0, _) => 0b100,
        (0x7FF, 0) => 0b010,
        (0x7FF, _) => 0b001,
        _ => 0,
    };
    sign << 3 | class
}

/// `fclassify` nibble.
pub fn fclassify(a: u32) -> u32 {
    let sign = a >> 31;
    let class = match ((a >> 23) & 0xFF, a & 0x7F_FFFF) {
        (0, _) => 0b100,
        (0xFF, 0) => 0b010,
        (0xFF, _) => 0b001,
        _ => 0,
    };
    sign << 3 | class
}

/// Host `f64` result, when the DCP policies cannot make it differ from IEEE
/// (no NaN, no subnormal operand or result).
pub fn host_matches(a: u64, b: u64, sub: bool) -> Option<u64> {
    let (x, y) = (f64::from_bits(a), f64::from_bits(b));
    let r = if sub { x - y } else { x + y };
    host_ok(&[x, y, r]).then(|| r.to_bits())
}

/// Host `f64` product where the policies cannot differ from IEEE: also
/// excludes a ±min-normal result, which IEEE may reach by rounding a tiny
/// value at subnormal precision while the DCP rounds at full precision
/// first and flushes.
pub fn host_mul(a: u64, b: u64) -> Option<u64> {
    let (x, y) = (f64::from_bits(a), f64::from_bits(b));
    let r = x * y;
    (host_ok(&[x, y, r]) && r.abs() != f64::MIN_POSITIVE).then(|| r.to_bits())
}

/// Host `f32` `+` / `-` / `*` (op = 0 / 1 / 2) where the policies agree.
pub fn host_f32(a: u32, b: u32, op: u8) -> Option<u32> {
    let (x, y) = (f32::from_bits(a), f32::from_bits(b));
    let r = match op {
        0 => x + y,
        1 => x - y,
        _ => x * y,
    };
    let ok =
        [x, y, r].iter().all(|v| !v.is_nan() && !v.is_subnormal()) && r.abs() != f32::MIN_POSITIVE;
    ok.then(|| r.to_bits())
}

/// Host `f64 as f32` where the policies agree.
pub fn host_d2f(a: u64) -> Option<u32> {
    let x = f64::from_bits(a);
    let r = x as f32;
    let ok = host_ok(&[x])
        && !(r != 0.0 && r.is_subnormal())
        && r.abs() != f32::MIN_POSITIVE
        && !(r == 0.0 && x != 0.0);
    ok.then(|| r.to_bits())
}

fn host_ok(v: &[f64]) -> bool {
    v.iter().all(|x| !x.is_nan() && !x.is_subnormal())
}

/// Special-value operand table: ±0, subnormals, min/max normal, 1 ± ulp,
/// half-ulp of 1.0, ±Inf, quiet / signalling / full-payload NaN (both signs).
pub fn specials() -> Vec<u64> {
    let mut v = vec![
        0,
        1,                     // min subnormal
        FRAC,                  // max subnormal
        1 << 52,               // min normal
        1 << 52 | 1,           // min normal + ulp
        2 << 52,               // 2 × min normal
        0x3FF << 52,           // 1.0
        0x3FF << 52 | 1,       // 1 + ulp
        0x3FE << 52 | FRAC,    // 1 - ulp/2
        0x3FF << 52 | 1 << 51, // 1.5
        0x400 << 52,           // 2.0
        0x3CA << 52,           // 2^-53 (half ulp of 1.0)
        0x3C9 << 52,           // 2^-54
        0x3CA << 52 | 1,       // just above half ulp of 1.0
        0x3FB999999999999A,    // 0.1
        0x7FE << 52 | FRAC,    // max finite
        0x7FE << 52,           // 2^1023
        0x7FF << 52,           // +Inf
        0x7FF8 << 48,          // quiet NaN
        0x7FF << 52 | 1,       // signalling NaN
        0x7FF << 52 | FRAC,    // NaN, all payload bits
        // Effective-add carry-out meeting a sticky-only tie: x just below
        // 2.0 plus an addend 11..50 binades down whose only bit below the
        // post-carry guard is its lsb (review-found; kills a NRDD mutant
        // that drops the sticky bit in the carry-out shift).
        0x3FFF_FFFF_FFFF_FFFF,
        0x3FFF_FFFF_FFFF_FFFC,
        0x3CD8_0000_0000_0001,
        0x3D80_0100_0000_0001,
        0x3D70_0100_0000_0001,
    ];
    let neg: Vec<u64> = v.iter().map(|x| x | 1 << 63).collect();
    v.extend(neg);
    v
}

/// binary64 operands for the step-B operations: dmul under- / overflow
/// edges (products straddling the FTZ and Inf thresholds, ties at 53 bits)
/// and the integer / binary32 conversion edges (±0.5 ties, 2^31 / 2^32
/// limits, the 2^52 - 2^32 conversion bias, binary32 range limits).
pub fn specials_b() -> Vec<u64> {
    let mut v = specials();
    let extra: &[f64] = &[
        0.5,
        2.5,
        3.5,
        1.0000000000000002 * 0.5, // just above 0.5
        0.49999999999999994,
        12345.5,
        2147483647.0,
        2147483647.5,
        2147483648.0,
        2147483648.5,
        2147483649.0,
        4294967295.0,
        4294967295.5,
        4294967296.0,
        4503595332403200.0, // 2^52 - 2^32
        4503599627370495.5,
        4503599627370496.0, // 2^52
        9007199254740991.0,
        3.4028234663852886e38,  // f32::MAX
        3.4028235677973366e38,  // f32::MAX + half ulp (rounds to Inf)
        3.4028235677973362e38,  // just below that
        1.1754943508222875e-38, // f32::MIN_POSITIVE
        1.1754942807573643e-38, // MIN_POSITIVE (1 - 2^-25): rounds up
        1.1754942106924411e-38, // MIN_POSITIVE (1 - 2^-24): flushes
        1.401298464324817e-45,  // f32 min subnormal
        1.0000000596046448,     // 1 + 2^-24 (binary32 tie)
        1.0000001788139343,     // 1 + 3·2^-24 (binary32 tie, round up)
        1e-160,
        1e160,
        1.3407807929942596e154,  // 2^512 (squares to 2^1024 → Inf)
        1.4916681462400413e-154, // 2^-511 (squares to 2^-1022)
        1.0547118733938987e-154, // 2^-511.5-ish (squares below min normal)
    ];
    for &x in extra {
        v.push(x.to_bits());
        v.push((-x).to_bits());
    }
    v.push(0x001F_FFFF_FFFF_FFFF);
    v.push(0x001F_FFFF_FFFF_FFFE);
    v.push(0x3FE0_0000_0000_0001); // 0.5 + ulp
    v.push(0x5FEF_FFFF_FFFF_FFFF); // √max-ish
    v
}

/// binary32 operand table.
pub fn specials_f32() -> Vec<u32> {
    let mut v: Vec<u32> = vec![
        0,
        1,           // min subnormal
        0x007F_FFFF, // max subnormal
        0x0080_0000, // min normal
        0x0080_0001,
        0x0100_0000,
        0x3F80_0000, // 1.0
        0x3F80_0001, // 1 + ulp
        0x3F7F_FFFF, // 1 - ulp/2
        0x3FC0_0000, // 1.5
        0x4000_0000, // 2.0
        0x3380_0000, // 2^-24 (half ulp of 1.0)
        0x3300_0000, // 2^-25
        0x3380_0001,
        0x3DCC_CCCD, // 0.1
        0x7F7F_FFFF, // max
        0x7F00_0000,
        0x7F80_0000, // Inf
        0x7FC0_0000, // qNaN
        0x7F80_0001, // sNaN
        0x7FFF_FFFF,
        0x3FFF_FFFF, // just below 2.0
        0x3F00_0000, // 0.5
        0x4020_0000, // 2.5
        0x4F00_0000, // 2^31
        0x4EFF_FFFF, // just below 2^31
        0x4F80_0000, // 2^32
        0x4F7F_FFFF, // just below 2^32
        0x5F80_0000, // 2^64
        0x1F80_0000, // 2^-64
        0x2000_0001,
        0x5F7F_FFFF,
    ];
    let neg: Vec<u32> = v.iter().map(|x| x | 1 << 31).collect();
    v.extend(neg);
    v
}

/// int32 operand table (also used as uint32).
pub fn specials_int() -> Vec<u32> {
    let mut v: Vec<u32> = vec![
        0,
        1,
        2,
        3,
        0x7F,
        0x00FF_FFFF,
        0x0100_0000,
        0x0100_0001, // 2^24 + 1: binary32 tie
        0x0100_0003,
        0x0100_0002,
        0x7FFF_FF80,
        0x7FFF_FFC0,
        0x7FFF_FFFF,
        0x8000_0000,
        0x8000_0001,
        0xFFFF_FF80,
        0xFFFF_FF7F,
        0xFFFF_FFFF,
        0x1234_5678,
        0xDEAD_BEEF,
    ];
    let neg: Vec<u32> = v.iter().map(|x| x.wrapping_neg()).collect();
    v.extend(neg);
    v
}
