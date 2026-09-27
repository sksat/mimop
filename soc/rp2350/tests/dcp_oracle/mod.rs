//! Independent binary64 reference for the RP2350 DCP tests.
//!
//! Add / subtract are computed *exactly* on a fixed-width big integer (every
//! finite binary64 is an integer multiple of 2^-1074, and the largest needs
//! 2099 bits) and then rounded once, nearest-even. That is a different
//! algorithm from the DCP datapath model (aligned 64-bit mantissas with a
//! sticky bit), and it does not go through host `f64` arithmetic, so it pins
//! signed zeros, NaN, overflow and the flush-to-zero policy on its own
//! terms. `host_matches` cross-checks it against host `f64` wherever the
//! DCP policies (FTZ, default NaN) cannot differ from IEEE.
//!
//! DCP policies mirrored here (datasheet §3.6.2.9 + emulator choices, all
//! HIL-unverified): subnormal inputs are zero (sign kept); a result whose
//! rounded biased exponent is < 1 becomes a zero with the result sign; every
//! NaN result is the default NaN 0x7FF8_0000_0000_0000.

#![allow(dead_code)]

use std::cmp::Ordering;

pub const DEFAULT_NAN: u64 = 0x7FF8_0000_0000_0000;
const SIGN: u64 = 1 << 63;
const INF: u64 = 0x7FF << 52;
const FRAC: u64 = (1 << 52) - 1;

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

    /// Bits `[lo, lo + 64)` as a u64.
    fn bits_from(&self, lo: u32) -> u64 {
        (0..64)
            .filter(|&j| lo + j < 64 * WORDS as u32 && self.bit(lo + j))
            .fold(0, |acc, j| acc | 1 << j)
    }
}

/// Class of an operand after the input flush.
enum Val {
    Nan,
    Inf(bool),
    /// Finite: sign and |value| in units of 2^-1074 (zero included).
    Fin(bool, Box<Big>),
}

fn unpack(bits: u64) -> Val {
    let neg = bits & SIGN != 0;
    let exp = (bits >> 52) & 0x7FF;
    let frac = bits & FRAC;
    match exp {
        0x7FF if frac != 0 => Val::Nan,
        0x7FF => Val::Inf(neg),
        0 => Val::Fin(neg, Box::new(Big::ZERO)), // FTZ on input
        e => Val::Fin(neg, Box::new(Big::shl(1 << 52 | frac, e as u32 - 1))),
    }
}

/// Round an exact magnitude (units of 2^-1074) to binary64, RNE, with
/// overflow to infinity and flush-to-zero of subnormal results.
fn round(neg: bool, mag: &Big) -> u64 {
    let sign = if neg { SIGN } else { 0 };
    let n = mag.bit_len();
    if n == 0 {
        return sign;
    }
    // value = m * 2^k * 2^-1074 with m in [2^52, 2^53); biased exp = k + 1.
    let (mut m, mut k) = if n <= 53 {
        (mag.bits_from(0) << (53 - n), n as i32 - 53)
    } else {
        let k = n - 53;
        let mut m = mag.bits_from(k) & ((1 << 53) - 1);
        let guard = mag.bit(k - 1);
        let sticky = mag.any_below(k - 1);
        if guard && (sticky || m & 1 == 1) {
            m += 1;
        }
        (m, k as i32)
    };
    if m == 1 << 53 {
        m >>= 1;
        k += 1;
    }
    let e = k + 1;
    if e >= 0x7FF {
        sign | INF
    } else if e < 1 {
        sign // FTZ on output
    } else {
        sign | (e as u64) << 52 | (m & FRAC)
    }
}

/// `a + b` (or `a - b` with `sub`) under the DCP policies.
pub fn add(a: u64, b: u64, sub: bool) -> u64 {
    let b = if sub { b ^ SIGN } else { b };
    match (unpack(a), unpack(b)) {
        (Val::Nan, _) | (_, Val::Nan) => DEFAULT_NAN,
        (Val::Inf(x), Val::Inf(y)) if x != y => DEFAULT_NAN,
        (Val::Inf(x), _) => {
            if x {
                SIGN | INF
            } else {
                INF
            }
        }
        (_, Val::Inf(y)) => {
            if y {
                SIGN | INF
            } else {
                INF
            }
        }
        (Val::Fin(xn, x), Val::Fin(yn, y)) => {
            let xz = x.bit_len() == 0;
            let yz = y.bit_len() == 0;
            if xz && yz {
                return if xn && yn { SIGN } else { 0 };
            }
            if xn == yn {
                round(xn, &x.add(&y))
            } else {
                match x.cmp(&y) {
                    Ordering::Equal => 0, // exact cancellation: +0 (RNE)
                    Ordering::Greater => round(xn, &x.sub(&y)),
                    Ordering::Less => round(yn, &y.sub(&x)),
                }
            }
        }
    }
}

fn flush_input(bits: u64) -> f64 {
    if (bits >> 52) & 0x7FF == 0 {
        f64::from_bits(bits & SIGN)
    } else {
        f64::from_bits(bits)
    }
}

/// Ordered comparison after the input flush (`None` = unordered).
pub fn cmp(a: u64, b: u64) -> Option<Ordering> {
    flush_input(a).partial_cmp(&flush_input(b))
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

/// Host `f64` result, when the DCP policies cannot make it differ from IEEE
/// (no NaN, no subnormal operand or result).
pub fn host_matches(a: u64, b: u64, sub: bool) -> Option<u64> {
    let (x, y) = (f64::from_bits(a), f64::from_bits(b));
    let r = if sub { x - y } else { x + y };
    let subnormal = |v: f64| v != 0.0 && v.is_subnormal();
    if x.is_nan() || y.is_nan() || r.is_nan() || subnormal(x) || subnormal(y) || subnormal(r) {
        return None;
    }
    Some(r.to_bits())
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
