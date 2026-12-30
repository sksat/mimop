//! Double precision for FPv5-D16, following DDI 0553 floating-point pseudocode.
//! The integer path keeps exact dyadics or a lower bound plus a sticky bit.
//! FPSCR controls and cumulative flags are shared with single precision.

use super::softfp::{
    AHP, DN, DZC, FZ, IDC, IOC, IXC, OFC, RMODE_MASK, Rounding, UFC, comparison_nzcv, to_int32,
};

pub const DEFAULT_NAN: u64 = 0x7ff8_0000_0000_0000;
const QUIET: u64 = 1 << 51;
const SIGN: u64 = 1 << 63;
// Fast paths admit no NaN operands or NaN-producing operations, so DN is irrelevant.
const SLOW_CONTROLS: u32 = RMODE_MASK | FZ;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fmt {
    Double,
    Single,
    Half,
}

impl Fmt {
    fn fields(self) -> (i32, u32, u32, u32) {
        match self {
            Self::Double => (-1022, 11, 52, 64),
            Self::Single => (-126, 8, 23, 32),
            Self::Half => (-14, 5, 10, 16),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Zero,
    Finite,
    Inf,
    QNaN,
    SNaN,
}

/// FPUnpack result. For `Finite`, the value is `(-1)^sign * sig * 2^exp`
/// with `sig != 0`.
#[derive(Debug, Clone, Copy)]
struct Unp {
    kind: Kind,
    sign: bool,
    sig: u64,
    exp: i32,
}

impl Unp {
    fn is_nan(&self) -> bool {
        matches!(self.kind, Kind::QNaN | Kind::SNaN)
    }
}

fn unpack(fpscr: &mut u32, x: u64) -> Unp {
    unpack_fmt(fpscr, x, Fmt::Double)
}

fn unpack_fmt(fpscr: &mut u32, x: u64, fmt: Fmt) -> Unp {
    let (min, e_bits, f, n) = fmt.fields();
    let sign = x >> (n - 1) != 0;
    let max = (1 << e_bits) - 1;
    let e = (x >> f) & max;
    let hidden = 1 << f;
    let frac = x & (hidden - 1);
    let scale = min - f as i32;
    let (kind, sig, exp) = match e {
        0 if frac == 0 => (Kind::Zero, 0, 0),
        0 if fmt != Fmt::Half && *fpscr & FZ != 0 => {
            *fpscr |= IDC;
            (Kind::Zero, 0, 0)
        }
        0 => (Kind::Finite, frac, scale),
        _ if e == max && (fmt != Fmt::Half || *fpscr & AHP == 0) => {
            let kind = if frac == 0 {
                Kind::Inf
            } else if frac & (hidden >> 1) != 0 {
                Kind::QNaN
            } else {
                Kind::SNaN
            };
            (kind, 0, 0)
        }
        _ => (Kind::Finite, frac | hidden, scale + e as i32 - 1),
    };
    Unp {
        kind,
        sign,
        sig,
        exp,
    }
}

/// FPProcessNaN (double precision).
fn process_nan(fpscr: &mut u32, u: &Unp, bits: u64) -> u64 {
    let mut r = bits;
    if u.kind == Kind::SNaN {
        r |= QUIET;
        *fpscr |= IOC;
    }
    if *fpscr & DN != 0 { DEFAULT_NAN } else { r }
}

/// FPProcessNaNs / FPProcessNaNs3: signalling NaNs first (operand order),
/// then quiet NaNs.
fn process_nans(fpscr: &mut u32, ops: &[(Unp, u64)]) -> Option<u64> {
    for kind in [Kind::SNaN, Kind::QNaN] {
        if let Some((u, bits)) = ops.iter().find(|(u, _)| u.kind == kind) {
            return Some(process_nan(fpscr, u, *bits));
        }
    }
    None
}

fn zero(sign: bool) -> u64 {
    (sign as u64) << 63
}

fn inf(sign: bool) -> u64 {
    zero(sign) | 0x7ff0_0000_0000_0000
}

fn invalid(fpscr: &mut u32) -> u64 {
    *fpscr |= IOC;
    DEFAULT_NAN
}

/// Sign of an exact-zero sum: '1' only in round towards minus infinity.
fn exact_zero(fpscr: u32) -> u64 {
    zero(Rounding::from_fpscr(fpscr) == Rounding::MinusInf)
}

/// `x - RoundDown(x)` compared with one half.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frac {
    Zero,
    Below,
    Half,
    Above,
}

/// FPRound of `(-1)^sign * (sig + s) * 2^exp` where `s` is 0 when
/// `sticky` is false and some value in (0, 1) when it is true. `sig` must
/// be nonzero. Returns the N-bit result in the low bits.
fn round(
    fpscr: &mut u32,
    fmt: Fmt,
    sign: bool,
    mut sig: u128,
    mut exp: i32,
    sticky: bool,
    rnd: Rounding,
) -> u64 {
    debug_assert!(sig != 0);
    let (min_exp, e_bits, f_bits, n) = fmt.fields();
    let sign_bit = (sign as u64) << (n - 1);
    // A sticky tail must already lie below the guard bit.
    debug_assert!(!sticky || sig.ilog2() > f_bits);
    let lz = sig.leading_zeros();
    if lz > 2 {
        sig <<= lz - 2;
        exp -= (lz - 2) as i32;
    }
    let exponent = exp + (127 - sig.leading_zeros() as i32);
    if fmt != Fmt::Half && *fpscr & FZ != 0 && exponent < min_exp {
        *fpscr |= UFC;
        return sign_bit;
    }
    let mut biased_exp = (exponent - min_exp + 1).max(0);
    // Exponent of the result's unit in the last place.
    let shift = (exponent.max(min_exp) - f_bits as i32 - exp) as u32;
    debug_assert!(shift >= 1);
    let (mut int_mant, frac) = if shift >= 128 {
        let frac = if shift > 128 {
            Frac::Below
        } else {
            let half = 1u128 << 127;
            match sig.cmp(&half) {
                core::cmp::Ordering::Less => Frac::Below,
                core::cmp::Ordering::Equal if !sticky => Frac::Half,
                _ => Frac::Above,
            }
        };
        (0u64, frac)
    } else {
        let rem = sig & ((1u128 << shift) - 1);
        let half = 1u128 << (shift - 1);
        let frac = if rem == 0 && !sticky {
            Frac::Zero
        } else if rem < half {
            Frac::Below
        } else if rem == half && !sticky {
            Frac::Half
        } else {
            Frac::Above
        };
        ((sig >> shift) as u64, frac)
    };
    if biased_exp == 0 && frac != Frac::Zero {
        *fpscr |= UFC;
    }
    let (round_up, overflow_to_inf) = match rnd {
        Rounding::TiesEven => (
            frac == Frac::Above || (frac == Frac::Half && int_mant & 1 == 1),
            true,
        ),
        Rounding::TiesAway => (matches!(frac, Frac::Above | Frac::Half), true),
        Rounding::PlusInf => (frac != Frac::Zero && !sign, !sign),
        Rounding::MinusInf => (frac != Frac::Zero && sign, sign),
        Rounding::Zero => (false, false),
    };
    let mut inexact = frac != Frac::Zero;
    if round_up {
        int_mant += 1;
        if int_mant == 1 << f_bits {
            biased_exp = 1; // denormal rounded up to the minimum normal
        }
        if int_mant == 1 << (f_bits + 1) {
            biased_exp += 1;
            int_mant >>= 1;
        }
    }
    let max_biased = if fmt == Fmt::Half && *fpscr & AHP != 0 {
        1 << e_bits
    } else {
        (1 << e_bits) - 1
    };
    let result = if biased_exp >= max_biased {
        if max_biased == 1 << e_bits {
            // Alternative half precision has no infinity: saturate + IOC.
            *fpscr |= IOC;
            inexact = false;
            sign_bit | ((1 << (n - 1)) - 1)
        } else {
            *fpscr |= OFC;
            inexact = true;
            let inf = ((1u64 << e_bits) - 1) << f_bits;
            sign_bit | if overflow_to_inf { inf } else { inf - 1 }
        }
    } else {
        sign_bit | ((biased_exp as u64) << f_bits) | (int_mant & ((1 << f_bits) - 1))
    };
    if inexact {
        *fpscr |= IXC;
    }
    result
}

fn round64(fpscr: &mut u32, sign: bool, sig: u128, exp: i32, sticky: bool) -> u64 {
    let rnd = Rounding::from_fpscr(*fpscr);
    round(fpscr, Fmt::Double, sign, sig, exp, sticky, rnd)
}

/// Align at bit 126, leaving one carry bit. Even a 106-bit product has
/// 21 trailing zeros here, so close operands cancel exactly. A discarded
/// tail implies a gap of at least 22 exponents, hence subtraction can
/// lose at most one leading bit and the tail stays below the guard bit.
fn add_core(
    sa: bool,
    ma: u128,
    ea: i32,
    sb: bool,
    mb: u128,
    eb: i32,
) -> Option<(bool, u128, i32, bool)> {
    let norm = |m: u128, e: i32, sign: bool| {
        let shift = m.leading_zeros() - 1;
        (e - shift as i32, m << shift, sign)
    };
    let a = norm(ma, ea, sa);
    let b = norm(mb, eb, sb);
    let ((exp, big, sign), (e, small, other)) = if a >= b { (a, b) } else { (b, a) };
    let gap = (exp - e) as u32;
    let sticky = gap > small.trailing_zeros();
    let aligned = small.checked_shr(gap).unwrap_or(0);
    let sig = if sign == other {
        big + aligned
    } else {
        // For 0 < tail < 1, -tail = -1 + (1 - tail).
        big - aligned - sticky as u128
    };
    (sig != 0).then_some((sign, sig, exp, sticky))
}

/// Test x*y == z for nearby normal values. Across a binade boundary
/// a 106-bit product can differ from z by only 2^(ilogb(z)-106).
/// Below exponent -968 that residual could vanish. Scaling z and the
/// smaller factor by 2^128 is exact and cannot overflow in this range.
#[inline]
fn product_inexact(x: f64, y: f64, z: f64) -> bool {
    if (z.to_bits() & !SIGN) >= (55 << 52) {
        return x.mul_add(y, -z) != 0.0;
    }
    const SCALE: f64 = f64::from_bits((1023 + 128) << 52);
    let (small, large) = if x.abs() < y.abs() { (x, y) } else { (y, x) };
    (small * SCALE).mul_add(large, -z * SCALE) != 0.0
}

/// Zero or normal (finite, not denormal).
#[inline(always)]
fn fast_in(x: u64) -> bool {
    let e = (x >> 52) & 0x7ff;
    e != 0x7ff && (e != 0 || x & !SIGN == 0)
}

/// Normal with a biased exponent of at least 2: neither tiny before
/// rounding nor overflowed.
#[inline(always)]
fn fast_out(x: u64) -> bool {
    let e = (x >> 52) & 0x7ff;
    (2..0x7ff).contains(&e)
}

#[inline(always)]
fn is_zero_bits(x: u64) -> bool {
    x & !SIGN == 0
}

// ---------------------------------------------------------------------------
// Arithmetic
// ---------------------------------------------------------------------------

/// FPAdd (double precision, FPSCR-controlled).
#[inline]
pub fn add(fpscr: &mut u32, a: u64, b: u64) -> u64 {
    if *fpscr & SLOW_CONTROLS == 0 && fast_in(a) && fast_in(b) {
        let (x, y) = (f64::from_bits(a), f64::from_bits(b));
        let s = x + y;
        let r = s.to_bits();
        // A zero sum of two floats is always exact (it is a multiple of
        // the smallest denormal), and RN gives IEEE's zero sign.
        if fast_out(r) || is_zero_bits(r) {
            if *fpscr & IXC == 0 {
                // TwoSum: the rounding error of `x + y` is exactly `err`.
                let bp = s - x;
                let err = (x - (s - bp)) + (y - bp);
                if err != 0.0 {
                    *fpscr |= IXC;
                }
            }
            return r;
        }
    }
    addsub_slow(fpscr, a, b, false)
}

/// FPSub (double precision, FPSCR-controlled).
#[inline]
pub fn sub(fpscr: &mut u32, a: u64, b: u64) -> u64 {
    if *fpscr & SLOW_CONTROLS == 0 && fast_in(a) && fast_in(b) {
        // x - y == x + (-y) bit for bit, NaNs excluded.
        return add(fpscr, a, b ^ SIGN);
    }
    addsub_slow(fpscr, a, b, true)
}

fn addsub_slow(fpscr: &mut u32, a: u64, b: u64, negate_b: bool) -> u64 {
    let ua = unpack(fpscr, a);
    let mut ub = unpack(fpscr, b);
    if let Some(r) = process_nans(fpscr, &[(ua, a), (ub, b)]) {
        return r;
    }
    ub.sign ^= negate_b;
    match (ua.kind, ub.kind) {
        (Kind::Inf, Kind::Inf) if ua.sign != ub.sign => invalid(fpscr),
        (Kind::Inf, _) => inf(ua.sign),
        (_, Kind::Inf) => inf(ub.sign),
        (Kind::Zero, Kind::Zero) if ua.sign == ub.sign => zero(ua.sign),
        (Kind::Zero, Kind::Zero) => exact_zero(*fpscr),
        (Kind::Zero, _) => round64(fpscr, ub.sign, ub.sig as u128, ub.exp, false),
        (_, Kind::Zero) => round64(fpscr, ua.sign, ua.sig as u128, ua.exp, false),
        _ => match add_core(
            ua.sign,
            ua.sig as u128,
            ua.exp,
            ub.sign,
            ub.sig as u128,
            ub.exp,
        ) {
            None => exact_zero(*fpscr),
            Some((s, sig, e, st)) => round64(fpscr, s, sig, e, st),
        },
    }
}

/// FPMul (double precision, FPSCR-controlled).
#[inline]
pub fn mul(fpscr: &mut u32, a: u64, b: u64) -> u64 {
    if *fpscr & SLOW_CONTROLS == 0 && fast_in(a) && fast_in(b) {
        let (x, y) = (f64::from_bits(a), f64::from_bits(b));
        let p = x * y;
        let r = p.to_bits();
        if fast_out(r) {
            if *fpscr & IXC == 0 && product_inexact(x, y, p) {
                *fpscr |= IXC;
            }
            return r;
        }
        if is_zero_bits(a) || is_zero_bits(b) {
            return r; // exact signed zero
        }
    }
    mul_slow(fpscr, a, b)
}

fn mul_slow(fpscr: &mut u32, a: u64, b: u64) -> u64 {
    let ua = unpack(fpscr, a);
    let ub = unpack(fpscr, b);
    if let Some(r) = process_nans(fpscr, &[(ua, a), (ub, b)]) {
        return r;
    }
    let sign = ua.sign ^ ub.sign;
    match (ua.kind, ub.kind) {
        (Kind::Inf, Kind::Zero) | (Kind::Zero, Kind::Inf) => invalid(fpscr),
        (Kind::Inf, _) | (_, Kind::Inf) => inf(sign),
        (Kind::Zero, _) | (_, Kind::Zero) => zero(sign),
        _ => {
            let sig = ua.sig as u128 * ub.sig as u128;
            round64(fpscr, sign, sig, ua.exp + ub.exp, false)
        }
    }
}

/// FPDiv (double precision, FPSCR-controlled).
#[inline]
pub fn div(fpscr: &mut u32, a: u64, b: u64) -> u64 {
    if *fpscr & SLOW_CONTROLS == 0 && fast_in(a) && fast_in(b) && !is_zero_bits(b) {
        let (x, y) = (f64::from_bits(a), f64::from_bits(b));
        let q = x / y;
        let r = q.to_bits();
        if fast_out(r) {
            if *fpscr & IXC == 0 && product_inexact(q, y, x) {
                *fpscr |= IXC;
            }
            return r;
        }
        if is_zero_bits(a) {
            return r;
        }
    }
    div_slow(fpscr, a, b)
}

fn div_slow(fpscr: &mut u32, a: u64, b: u64) -> u64 {
    let ua = unpack(fpscr, a);
    let ub = unpack(fpscr, b);
    if let Some(r) = process_nans(fpscr, &[(ua, a), (ub, b)]) {
        return r;
    }
    let sign = ua.sign ^ ub.sign;
    match (ua.kind, ub.kind) {
        (Kind::Inf, Kind::Inf) | (Kind::Zero, Kind::Zero) => invalid(fpscr),
        (Kind::Inf, _) => inf(sign),
        (_, Kind::Zero) => {
            *fpscr |= DZC;
            inf(sign)
        }
        (Kind::Zero, _) | (_, Kind::Inf) => zero(sign),
        _ => {
            // Even a one-bit numerator needs a full quotient and guard bit.
            let shift = (ua.sig as u128).leading_zeros();
            let n = (ua.sig as u128) << shift;
            let d = ub.sig as u128;
            round64(
                fpscr,
                sign,
                n / d,
                ua.exp - ub.exp - shift as i32,
                !n.is_multiple_of(d),
            )
        }
    }
}

/// FPSqrt (double precision, FPSCR-controlled).
#[inline]
pub fn sqrt(fpscr: &mut u32, a: u64) -> u64 {
    if *fpscr & SLOW_CONTROLS == 0 && fast_in(a) && (a >> 63 == 0 || is_zero_bits(a)) {
        if is_zero_bits(a) {
            return a; // sqrt(+-0) = +-0
        }
        let x = f64::from_bits(a);
        let s = x.sqrt();
        if *fpscr & IXC == 0 && product_inexact(s, s, x) {
            *fpscr |= IXC;
        }
        return s.to_bits();
    }
    sqrt_slow(fpscr, a)
}

fn sqrt_slow(fpscr: &mut u32, a: u64) -> u64 {
    let u = unpack(fpscr, a);
    match u.kind {
        Kind::QNaN | Kind::SNaN => process_nan(fpscr, &u, a),
        Kind::Zero => zero(u.sign),
        Kind::Inf if !u.sign => inf(false),
        _ if u.sign => invalid(fpscr),
        _ => {
            // Keep the scale even and the root at least 63 bits wide.
            let m = u.sig as u128;
            let shift = m.leading_zeros() as i32;
            let shift = shift - ((shift - u.exp) & 1);
            let x = m << shift;
            let r = x.isqrt();
            round64(fpscr, false, r, (u.exp - shift) / 2, r * r != x)
        }
    }
}

/// Exact sig * 2^exp for normals, including the implicit bit.
#[inline]
fn normal(bits: u64) -> Option<(u128, i32)> {
    let exp = ((bits >> 52) & 0x7ff) as i32;
    let sig = (bits & ((1 << 52) - 1)) | (1 << 52);
    (1..=2046)
        .contains(&exp)
        .then_some((sig as u128, exp - 1023 - 52))
}

/// FPMulAdd(addend, op1, op2) = addend + op1 * op2 with a single rounding
/// (double precision, FPSCR-controlled).
#[inline]
pub fn mul_add(fpscr: &mut u32, addend: u64, a: u64, b: u64) -> u64 {
    if *fpscr & (SLOW_CONTROLS | DN) == 0
        && let Some((c, ec)) = normal(addend)
        && let Some((x, ex)) = normal(a)
        && let Some((y, ey)) = normal(b)
        && let Some((sign, sig, exp, sticky)) = add_core(
            addend & SIGN != 0,
            c,
            ec,
            (a ^ b) & SIGN != 0,
            x * y,
            ex + ey,
        )
    {
        // add_core keeps any sticky tail below the guard even after cancellation.
        let shift = sig.leading_zeros();
        let normalized = sig << shift;
        let mut biased = exp + 127 - shift as i32 + 1023;
        let mut mant = (normalized >> (128 - 53)) as u64;
        let rem = normalized << 53;
        let half = 1u128 << 127;
        if rem > half || (rem == half && (sticky || mant & 1 != 0)) {
            mant += 1;
            if mant == 1 << 53 {
                mant >>= 1;
                biased += 1;
            }
        }
        // A rounded minimum normal may have been tiny before rounding.
        if (2..=2046).contains(&biased) {
            if sticky || rem != 0 {
                *fpscr |= IXC;
            }
            return ((sign as u64) << 63) | ((biased as u64) << 52) | (mant & ((1 << 52) - 1));
        }
    }
    mul_add_slow(fpscr, addend, a, b)
}

#[inline(never)]
fn mul_add_slow(fpscr: &mut u32, addend: u64, a: u64, b: u64) -> u64 {
    let uc = unpack(fpscr, addend);
    let ua = unpack(fpscr, a);
    let ub = unpack(fpscr, b);
    let inf_times_zero = matches!(
        (ua.kind, ub.kind),
        (Kind::Inf, Kind::Zero) | (Kind::Zero, Kind::Inf)
    );
    let nan = process_nans(fpscr, &[(uc, addend), (ua, a), (ub, b)]);
    if uc.kind == Kind::QNaN && inf_times_zero {
        return invalid(fpscr);
    }
    if let Some(r) = nan {
        return r;
    }
    let sp = ua.sign ^ ub.sign;
    let infp = ua.kind == Kind::Inf || ub.kind == Kind::Inf;
    let zerop = ua.kind == Kind::Zero || ub.kind == Kind::Zero;
    let infc = uc.kind == Kind::Inf;
    if inf_times_zero || (infc && infp && uc.sign != sp) {
        invalid(fpscr)
    } else if infc {
        inf(uc.sign)
    } else if infp {
        inf(sp)
    } else if uc.kind == Kind::Zero && zerop {
        if uc.sign == sp {
            zero(sp)
        } else {
            exact_zero(*fpscr)
        }
    } else if zerop {
        round64(fpscr, uc.sign, uc.sig as u128, uc.exp, false)
    } else {
        let pm = ua.sig as u128 * ub.sig as u128;
        let pe = ua.exp + ub.exp;
        if uc.kind == Kind::Zero {
            return round64(fpscr, sp, pm, pe, false);
        }
        match add_core(uc.sign, uc.sig as u128, uc.exp, sp, pm, pe) {
            None => exact_zero(*fpscr),
            Some((s, sig, e, st)) => round64(fpscr, s, sig, e, st),
        }
    }
}

/// FPCompare: the NZCV nibble (`0b1000` less, `0b0110` equal, `0b0010`
/// greater, `0b0011` unordered). IOC on a signalling NaN, or on any NaN
/// when `quiet_nan_exc` (VCMPE).
#[inline]
pub fn compare(fpscr: &mut u32, a: u64, b: u64, quiet_nan_exc: bool) -> u32 {
    let (x, y) = (f64::from_bits(a), f64::from_bits(b));
    if (*fpscr & FZ == 0 || !(x.is_subnormal() || y.is_subnormal()))
        && let Some(order) = x.partial_cmp(&y)
    {
        return comparison_nzcv(order);
    }
    compare_slow(fpscr, a, b, quiet_nan_exc)
}

#[inline(never)]
fn compare_slow(fpscr: &mut u32, a: u64, b: u64, quiet_nan_exc: bool) -> u32 {
    let ua = unpack(fpscr, a);
    let ub = unpack(fpscr, b);
    if ua.is_nan() || ub.is_nan() {
        if ua.kind == Kind::SNaN || ub.kind == Kind::SNaN || quiet_nan_exc {
            *fpscr |= IOC;
        }
        return 0b0011;
    }
    comparison_nzcv(cmp_values(&ua, &ub))
}

/// Magnitudes are monotone in the IEEE encoding, with both zeros equal.
fn cmp_values(a: &Unp, b: &Unp) -> core::cmp::Ordering {
    fn key(u: &Unp) -> i64 {
        let mag = match u.kind {
            Kind::Inf => inf(false),
            Kind::Zero => 0,
            _ => (((u.exp + 1074) as u64) << 52) + u.sig,
        } as i64;
        if u.sign { -mag } else { mag }
    }
    key(a).cmp(&key(b))
}

/// Round `(-1)^sign * sig * 2^exp` to an integer: `(RoundDown + round_up,
/// inexact)` per FPToFixed / FPRoundInt. Large positive shifts are
/// capped because all such results saturate even for unsigned 32-bit output.
fn round_to_int(sign: bool, sig: u64, exp: i32, rnd: Rounding) -> (i128, bool) {
    let n = if sign { -(sig as i128) } else { sig as i128 };
    if exp >= 0 {
        return (n << exp.min(64), false);
    }
    // |n| < 2^53, so beyond 54 fraction bits the classification no longer
    // changes: clamp the shift.
    let s = (-exp).min(60) as u32;
    let int_result = n >> s; // RoundDown (arithmetic shift floors)
    let rem = n - (int_result << s); // in [0, 2^s)
    let half = 1i128 << (s - 1);
    let frac = if rem == 0 {
        Frac::Zero
    } else if rem < half {
        Frac::Below
    } else if rem == half {
        Frac::Half
    } else {
        Frac::Above
    };
    let odd = int_result & 1 == 1;
    let round_up = match rnd {
        Rounding::TiesEven => frac == Frac::Above || (frac == Frac::Half && odd),
        Rounding::PlusInf => frac != Frac::Zero,
        Rounding::MinusInf => false,
        Rounding::Zero => frac != Frac::Zero && int_result < 0,
        Rounding::TiesAway => frac == Frac::Above || (frac == Frac::Half && int_result >= 0),
    };
    (int_result + round_up as i128, frac != Frac::Zero)
}

/// FPToFixed(op, M = `size`, `fbits`, `unsigned`, `rnd`) with the result
/// zero-/sign-extended to 32 bits as VCVT writes it. NaN → 0 (IOC),
/// out-of-range → saturated (IOC, no IXC), otherwise IXC when inexact.
#[inline]
pub fn to_fixed(
    fpscr: &mut u32,
    bits: u64,
    fbits: u8,
    size: u8,
    unsigned: bool,
    rnd: Rounding,
) -> u32 {
    let x = f64::from_bits(bits);
    if fbits == 0
        && size == 32
        && x.is_finite()
        && (*fpscr & FZ == 0 || !x.is_subnormal())
        && let Some(result) = to_int32(fpscr, x, unsigned, rnd)
    {
        return result;
    }
    to_fixed_slow(fpscr, bits, fbits, size, unsigned, rnd)
}

#[inline(never)]
fn to_fixed_slow(
    fpscr: &mut u32,
    bits: u64,
    fbits: u8,
    size: u8,
    unsigned: bool,
    rnd: Rounding,
) -> u32 {
    let u = unpack(fpscr, bits);
    let (int_result, inexact) = match u.kind {
        Kind::QNaN | Kind::SNaN => {
            *fpscr |= IOC;
            (0, false)
        }
        Kind::Zero => (0, false),
        // Anything at or above 2^100 saturates like infinity does.
        Kind::Inf => (
            if u.sign {
                -(1i128 << 100)
            } else {
                1i128 << 100
            },
            false,
        ),
        Kind::Finite => round_to_int(u.sign, u.sig, u.exp + fbits as i32, rnd),
    };
    let (lo, hi) = if unsigned {
        (0i128, (1i128 << size) - 1)
    } else {
        (-(1i128 << (size - 1)), (1i128 << (size - 1)) - 1)
    };
    let sat = int_result.clamp(lo, hi);
    if sat != int_result {
        *fpscr |= IOC;
    } else if inexact {
        *fpscr |= IXC;
    }
    sat as i32 as u32
}

/// FixedToFP(operand<size-1:0>, 64, `fbits`, `unsigned`, `rnd`).
#[inline]
pub fn fixed_to_fp(
    fpscr: &mut u32,
    bits: u32,
    fbits: u8,
    size: u8,
    unsigned: bool,
    rnd: Rounding,
) -> u64 {
    if fbits == 0 && size == 32 {
        let v = if unsigned {
            bits as i64
        } else {
            bits as i32 as i64
        };
        return (v as f64).to_bits();
    }
    fixed_to_fp_slow(fpscr, bits, fbits, size, unsigned, rnd)
}

#[inline(never)]
fn fixed_to_fp_slow(
    fpscr: &mut u32,
    bits: u32,
    fbits: u8,
    size: u8,
    unsigned: bool,
    rnd: Rounding,
) -> u64 {
    let v: i64 = match (size, unsigned) {
        (16, true) => bits as u16 as i64,
        (16, false) => bits as u16 as i16 as i64,
        (_, true) => bits as i64,
        (_, false) => bits as i32 as i64,
    };
    if v == 0 {
        return 0;
    }
    round(
        fpscr,
        Fmt::Double,
        v < 0,
        v.unsigned_abs() as u128,
        -(fbits as i32),
        false,
        rnd,
    )
}

/// FPRoundInt(op, `rnd`, `exact`): VRINT*. Only VRINTX (`exact`) signals
/// Inexact.
pub fn round_int(fpscr: &mut u32, bits: u64, rnd: Rounding, exact: bool) -> u64 {
    let u = unpack(fpscr, bits);
    match u.kind {
        Kind::QNaN | Kind::SNaN => process_nan(fpscr, &u, bits),
        Kind::Inf => inf(u.sign),
        Kind::Zero => zero(u.sign),
        Kind::Finite => {
            if u.exp >= 0 {
                return bits; // already integral
            }
            let (int_result, inexact) = round_to_int(u.sign, u.sig, u.exp, rnd);
            if inexact && exact {
                *fpscr |= IXC;
            }
            if int_result == 0 {
                zero(u.sign)
            } else {
                // |int_result| <= 2^53: exact, no flags.
                let rm = Rounding::from_fpscr(*fpscr);
                round(
                    fpscr,
                    Fmt::Double,
                    u.sign,
                    int_result.unsigned_abs(),
                    0,
                    false,
                    rm,
                )
            }
        }
    }
}

/// FPConvert rounds directly to the destination to avoid double rounding.
fn convert(fpscr: &mut u32, bits: u64, src: Fmt, dst: Fmt) -> u64 {
    let u = unpack_fmt(fpscr, bits, src);
    let (_, e, f, n) = dst.fields();
    let sign = (u.sign as u64) << (n - 1);
    let infinity = ((1 << e) - 1) << f;
    let ahp = dst == Fmt::Half && *fpscr & AHP != 0;
    match u.kind {
        Kind::QNaN | Kind::SNaN => {
            if u.kind == Kind::SNaN || ahp {
                *fpscr |= IOC;
            }
            if ahp {
                return sign;
            }
            let default = infinity | (1 << (f - 1));
            if *fpscr & DN != 0 {
                return default;
            }
            let src_f = src.fields().2;
            let payload = bits & ((1 << src_f) - 1);
            sign | default
                | if src_f > f {
                    payload >> (src_f - f)
                } else {
                    payload << (f - src_f)
                }
        }
        Kind::Inf if ahp => {
            *fpscr |= IOC;
            sign | 0x7fff
        }
        Kind::Inf => sign | infinity,
        Kind::Zero => sign,
        Kind::Finite => round(
            fpscr,
            dst,
            u.sign,
            u.sig as u128,
            u.exp,
            false,
            Rounding::from_fpscr(*fpscr),
        ),
    }
}

pub fn f64_to_f32(fpscr: &mut u32, bits: u64) -> u32 {
    convert(fpscr, bits, Fmt::Double, Fmt::Single) as u32
}

pub fn f32_to_f64(fpscr: &mut u32, bits: u32) -> u64 {
    convert(fpscr, bits.into(), Fmt::Single, Fmt::Double)
}

pub fn f64_to_f16(fpscr: &mut u32, bits: u64) -> u16 {
    convert(fpscr, bits, Fmt::Double, Fmt::Half) as u16
}

pub fn f16_to_f64(fpscr: &mut u32, bits: u16) -> u64 {
    convert(fpscr, bits.into(), Fmt::Half, Fmt::Double)
}

/// FPMaxNum / FPMinNum (VMAXNM / VMINNM): a lone quiet NaN operand is
/// replaced by the infinity that loses; then FPMax / FPMin (NaN
/// processing, max(+0, -0) = +0, min(+0, -0) = -0, FZ flushing).
pub fn max_min_num(fpscr: &mut u32, a: u64, b: u64, min: bool) -> u64 {
    let is_qnan = |x: u64| x & DEFAULT_NAN == DEFAULT_NAN;
    let loser = inf(!min);
    let (a, b) = match (is_qnan(a), is_qnan(b)) {
        (true, false) => (loser, b),
        (false, true) => (a, loser),
        _ => (a, b),
    };
    let ua = unpack(fpscr, a);
    let ub = unpack(fpscr, b);
    if let Some(r) = process_nans(fpscr, &[(ua, a), (ub, b)]) {
        return r;
    }
    let ord = cmp_values(&ua, &ub);
    let pick_a = if min {
        ord == core::cmp::Ordering::Less
    } else {
        ord == core::cmp::Ordering::Greater
    };
    let (u, w) = if pick_a { (ua, a) } else { (ub, b) };
    match u.kind {
        Kind::Zero => {
            let s = if min {
                ua.sign || ub.sign
            } else {
                ua.sign && ub.sign
            };
            zero(s)
        }
        // Infinities and (unflushed) finite values are returned as is:
        // FPRound of an exactly representable value is exact.
        _ => w,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mainline::softfp::tests::{FLOAT_CASES, INT_CASES, check_conversion, initial_fpscr};
    use proptest::prelude::*;

    fn check_mul_add(c: u64, a: u64, b: u64) {
        for initial in initial_fpscr() {
            let (mut actual, mut expected) = (initial, initial);
            assert_eq!(
                (mul_add(&mut actual, c, a, b), actual),
                (mul_add_slow(&mut expected, c, a, b), expected),
                "{c:016x} + {a:016x} * {b:016x}, FPSCR={initial:08x}"
            );
        }
    }

    fn check_compare(a: u64, b: u64) {
        for initial in initial_fpscr() {
            for signaling in [false, true] {
                let (mut actual, mut expected) = (initial, initial);
                assert_eq!(
                    (compare(&mut actual, a, b, signaling), actual),
                    (compare_slow(&mut expected, a, b, signaling), expected),
                    "{a:016x}, {b:016x}, signaling={signaling}, FPSCR={initial:08x}"
                );
            }
        }
    }

    #[test]
    fn conversions_at_integer_boundaries() {
        for bits in INT_CASES {
            check_conversion(bits, fixed_to_fp, fixed_to_fp_slow);
        }
        for x in FLOAT_CASES.into_iter().chain([
            f64::MIN_POSITIVE,
            f64::MAX,
            f64::MIN,
            f64::NAN,
            f64::from_bits(0x7ff0_0000_0000_0001),
        ]) {
            for v in [x.next_down(), x, x.next_up()] {
                check_conversion(v.to_bits(), to_fixed, to_fixed_slow);
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]
        #[test]
        fn conversions_match_integer_model(x in any::<u64>(), i in any::<u32>()) {
            check_conversion(x, to_fixed, to_fixed_slow);
            check_conversion(i, fixed_to_fp, fixed_to_fp_slow);
        }
    }

    fn operand() -> impl Strategy<Value = u64> {
        prop_oneof![
            any::<u64>(),
            (
                any::<u64>(),
                prop::sample::select(vec![0u64, 1, 2, 1022, 1023, 1024, 2045, 2046, 2047])
            )
                .prop_map(|(bits, exp)| (bits & 0x800f_ffff_ffff_ffff) | (exp << 52)),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(4096))]
        #[test]
        fn arithmetic_matches_integer_model(c in operand(), a in operand(), b in operand()) {
            check_mul_add(c, a, b);
            check_compare(a, b);
            let cancel = -(f64::from_bits(a) * f64::from_bits(b));
            if cancel.is_normal() {
                for x in [cancel.next_down(), cancel, cancel.next_up()] {
                    check_mul_add(x.to_bits(), a, b);
                }
            }
        }
    }

    #[test]
    fn mul_add_at_midpoints() {
        let one = 1.0f64.to_bits();
        let half = (f64::EPSILON / 2.0).to_bits();
        for (c, h) in [
            (one, half),
            (one + 1, half),
            (2.0f64.to_bits() - 1, half),
            (f64::MAX.to_bits(), (1023 + 970u64) << 52),
        ] {
            for sign in [0, SIGN] {
                for b in [one - 1, one, one + 1] {
                    check_mul_add(c | sign, h | sign, b);
                }
            }
        }
        // At an exact product midpoint the far addend alone decides the tie.
        for a in [one + 1, one + 3] {
            for sign in [0, SIGN] {
                check_mul_add(sign | (1 << 52), a, 1.5f64.to_bits());
            }
        }
    }

    #[test]
    fn mul_add_at_range_and_precision_boundaries() {
        let one = 1.0f64.to_bits();
        check_mul_add(4.0f64.to_bits(), 2.0f64.to_bits(), 4.0f64.to_bits());
        check_mul_add(one | SIGN, one, one);
        check_mul_add(one | SIGN, one + 1, one - 2);
        let min = f64::MIN_POSITIVE.to_bits();
        check_mul_add(min, min | SIGN, (f64::EPSILON / 2.0).to_bits());
        for gap in [53, 54, 106, 107, 110, 127, 128, 1022] {
            let small = (1023u64 - gap) << 52;
            for sign in [0, SIGN] {
                check_mul_add(small | sign, one, one);
                check_mul_add(one | sign, small, one);
                check_mul_add(one | sign, small + 1, one + 1);
            }
        }
        for exp in [1u64, 2, 1022, 1023, 1024, 2045, 2046] {
            let x = exp << 52;
            for c in [x - 1, x, x + 1, f64::MAX.to_bits()] {
                check_mul_add(c | SIGN, x, one);
                check_mul_add(c, x, one - 1);
            }
        }
    }

    #[test]
    fn compare_special_operands() {
        let values = [
            0,
            1,
            (1 << 52) - 1,
            1 << 52,
            1.0f64.to_bits(),
            f64::INFINITY.to_bits(),
            DEFAULT_NAN,
            0x7ff0_0000_0000_0001,
        ]
        .into_iter()
        .flat_map(|x| [x, x | SIGN]);
        for a in values.clone() {
            for b in values.clone() {
                check_compare(a, b);
            }
        }
    }
}
