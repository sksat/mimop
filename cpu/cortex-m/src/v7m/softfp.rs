//! Bit-exact single-precision soft-float for the Cortex-M33 FPU
//! (FPv5-SP-D16), following the Armv8-M ARM floating-point pseudocode
//! (FPUnpack, FPRound, FPProcessNaN(s), FPAdd/FPSub/FPMul/FPDiv/FPSqrt/
//! FPMulAdd, FPCompare, FPToFixed/FixedToFP, FPRoundInt, FPConvert,
//! FPMaxNum/FPMinNum) including the FPSCR controls and flags:
//!
//! * `RMode` (bits 23:22) selects the rounding of every FPSCR-rounded
//!   operation; instructions with an explicit rounding pass it in.
//! * `FZ` (bit 24) flushes single-precision denormal inputs to zero
//!   (setting IDC) and results that are tiny *before rounding* to a signed
//!   zero (setting UFC only, not IXC). Half-precision values are never
//!   flushed.
//! * `DN` (bit 25) replaces every NaN result by the default NaN
//!   `0x7FC0_0000` (`0x7E00` for half precision).
//! * `AHP` (bit 26) selects the alternative half-precision format for
//!   VCVTB/VCVTT: exponent 31 is an ordinary exponent (no Inf/NaN),
//!   converting a NaN gives zero and an infinity or overflow gives the
//!   largest magnitude, each raising IOC.
//! * Cumulative exception flags IOC, DZC, OFC, UFC, IXC (bits 0-4) and IDC
//!   (bit 7) are ORed in exactly where the pseudocode calls
//!   FPProcessException. M-profile has no trap enables, so an exception
//!   only sets its flag. Underflow uses tininess *before rounding*
//!   (FPRound's `biased_exp == 0` test) and is signalled only when the
//!   result is also inexact.
//!
//! Every operation takes the live FPSCR by `&mut u32`: control bits are
//! read from it and flags are ORed into it.
//!
//! Implementation: operands unpack to `sig * 2^exp` integers; sums,
//! products, quotients and square roots are formed exactly or with a
//! sticky bit far below the rounding point in a `u128`, and `round`
//! is FPRound on that representation. The common case — RN, FZ = 0,
//! DN = 0, zero/normal operands and a normal result — uses the host's
//! IEEE round-to-nearest f32/f64 arithmetic plus an exactness check for IXC,
//! which gives the same bits and flags.

/// FPSCR.IOC — Invalid Operation cumulative flag.
pub const IOC: u32 = 1 << 0;
/// FPSCR.DZC — Division by Zero cumulative flag.
pub const DZC: u32 = 1 << 1;
/// FPSCR.OFC — Overflow cumulative flag.
pub const OFC: u32 = 1 << 2;
/// FPSCR.UFC — Underflow cumulative flag.
pub const UFC: u32 = 1 << 3;
/// FPSCR.IXC — Inexact cumulative flag.
pub const IXC: u32 = 1 << 4;
/// FPSCR.IDC — Input Denormal cumulative flag.
pub const IDC: u32 = 1 << 7;
/// FPSCR.RMode field (bits 23:22).
pub const RMODE_MASK: u32 = 3 << 22;
/// FPSCR.FZ — flush-to-zero.
pub const FZ: u32 = 1 << 24;
/// FPSCR.DN — default NaN.
pub const DN: u32 = 1 << 25;
/// FPSCR.AHP — alternative half-precision.
pub const AHP: u32 = 1 << 26;
/// FPSCR bits implemented by the Cortex-M33 FPU (FPv5-SP, no MVE):
/// N Z C V, AHP, DN, FZ, RMode, IDC and IXC/UFC/OFC/DZC/IOC. Everything
/// else (QC, FZ16, LTPSIZE, the ARMv7-A Len/Stride and trap enables) is
/// RES0: reads as zero, writes ignored.
pub const FPSCR_MASK: u32 = 0xF7C0_009F;
/// FPDefaultNaN for single precision.
pub const DEFAULT_NAN: u32 = 0x7FC0_0000;

const QUIET: u32 = 0x0040_0000;
/// FPSCR bits that force the slow path (anything but RN / FZ = 0 / DN = 0).
const SLOW_CONTROLS: u32 = RMODE_MASK | FZ | DN;

/// FPRounding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rounding {
    /// Round to nearest, ties to even (RN).
    TiesEven,
    /// Round towards plus infinity (RP).
    PlusInf,
    /// Round towards minus infinity (RM).
    MinusInf,
    /// Round towards zero (RZ).
    Zero,
    /// Round to nearest, ties away from zero (VRINTA / VCVTA only).
    TiesAway,
}

impl Rounding {
    /// The rounding selected by FPSCR.RMode.
    pub fn from_fpscr(fpscr: u32) -> Rounding {
        match (fpscr >> 22) & 3 {
            0 => Rounding::TiesEven,
            1 => Rounding::PlusInf,
            2 => Rounding::MinusInf,
            _ => Rounding::Zero,
        }
    }
}

// ---------------------------------------------------------------------------
// Unpack / NaN handling
// ---------------------------------------------------------------------------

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
    sig: u32,
    exp: i32,
}

impl Unp {
    fn is_nan(&self) -> bool {
        matches!(self.kind, Kind::QNaN | Kind::SNaN)
    }
}

/// FPUnpack, single precision (FZ flushes a denormal to zero + IDC).
fn unpack(fpscr: &mut u32, x: u32) -> Unp {
    let sign = x >> 31 != 0;
    let e = (x >> 23) & 0xFF;
    let frac = x & 0x007F_FFFF;
    let (kind, sig, exp) = match e {
        0 if frac == 0 => (Kind::Zero, 0, 0),
        0 if *fpscr & FZ != 0 => {
            *fpscr |= IDC;
            (Kind::Zero, 0, 0)
        }
        0 => (Kind::Finite, frac, -149),
        0xFF if frac == 0 => (Kind::Inf, 0, 0),
        0xFF if frac & QUIET != 0 => (Kind::QNaN, 0, 0),
        0xFF => (Kind::SNaN, 0, 0),
        _ => (Kind::Finite, frac | 0x0080_0000, e as i32 - 150),
    };
    Unp {
        kind,
        sign,
        sig,
        exp,
    }
}

/// FPUnpack, half precision (never flushed; AHP makes exponent 31 normal).
fn unpack16(fpscr: u32, h: u16) -> Unp {
    let sign = h >> 15 != 0;
    let e = ((h >> 10) & 0x1F) as i32;
    let frac = (h & 0x3FF) as u32;
    let (kind, sig, exp) = match e {
        0 if frac == 0 => (Kind::Zero, 0, 0),
        0 => (Kind::Finite, frac, -24),
        31 if fpscr & AHP == 0 => {
            if frac == 0 {
                (Kind::Inf, 0, 0)
            } else if frac & 0x200 != 0 {
                (Kind::QNaN, 0, 0)
            } else {
                (Kind::SNaN, 0, 0)
            }
        }
        _ => (Kind::Finite, frac | 0x400, e - 25),
    };
    Unp {
        kind,
        sign,
        sig,
        exp,
    }
}

/// FPProcessNaN (single precision).
fn process_nan(fpscr: &mut u32, u: &Unp, bits: u32) -> u32 {
    let mut r = bits;
    if u.kind == Kind::SNaN {
        r |= QUIET;
        *fpscr |= IOC;
    }
    if *fpscr & DN != 0 { DEFAULT_NAN } else { r }
}

/// FPProcessNaNs / FPProcessNaNs3: signalling NaNs first (operand order),
/// then quiet NaNs.
fn process_nans(fpscr: &mut u32, ops: &[(Unp, u32)]) -> Option<u32> {
    for kind in [Kind::SNaN, Kind::QNaN] {
        if let Some((u, bits)) = ops.iter().find(|(u, _)| u.kind == kind) {
            return Some(process_nan(fpscr, u, *bits));
        }
    }
    None
}

fn zero(sign: bool) -> u32 {
    (sign as u32) << 31
}

fn inf(sign: bool) -> u32 {
    zero(sign) | 0x7F80_0000
}

fn invalid(fpscr: &mut u32) -> u32 {
    *fpscr |= IOC;
    DEFAULT_NAN
}

/// Sign of an exact-zero sum: '1' only in round towards minus infinity.
fn exact_zero(fpscr: u32) -> u32 {
    zero(Rounding::from_fpscr(fpscr) == Rounding::MinusInf)
}

// ---------------------------------------------------------------------------
// FPRound
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fmt {
    Single,
    Half,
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
) -> u32 {
    debug_assert!(sig != 0);
    let (min_exp, e_bits, f_bits, n) = match fmt {
        Fmt::Single => (-126, 8u32, 23u32, 32u32),
        Fmt::Half => (-14, 5, 10, 16),
    };
    let sign_bit = (sign as u32) << (n - 1);
    // Normalise the MSB to bit 125 so the rounding point is always at
    // least 100 bits above the sticky position.
    let lz = sig.leading_zeros();
    if lz > 2 {
        sig <<= lz - 2;
        exp -= (lz - 2) as i32;
    }
    let exponent = exp + (127 - sig.leading_zeros() as i32);
    if fmt == Fmt::Single && *fpscr & FZ != 0 && exponent < min_exp {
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
            let inf = ((1u32 << e_bits) - 1) << f_bits;
            sign_bit | if overflow_to_inf { inf } else { inf - 1 }
        }
    } else {
        sign_bit | ((biased_exp as u32) << f_bits) | (int_mant as u32 & ((1 << f_bits) - 1))
    };
    if inexact {
        *fpscr |= IXC;
    }
    result
}

fn round32(fpscr: &mut u32, sign: bool, sig: u128, exp: i32, sticky: bool) -> u32 {
    let rnd = Rounding::from_fpscr(*fpscr);
    round(fpscr, Fmt::Single, sign, sig, exp, sticky, rnd)
}

// ---------------------------------------------------------------------------
// Exact sum core
// ---------------------------------------------------------------------------

/// `(-1)^sa * ma * 2^ea + (-1)^sb * mb * 2^eb` for nonzero `ma`, `mb`
/// below 2^63. Returns `None` for an exact zero, else
/// `(sign, sig, exp, sticky)` for `round`.
fn add_core(
    sa: bool,
    ma: u64,
    ea: i32,
    sb: bool,
    mb: u64,
    eb: i32,
) -> Option<(bool, u128, i32, bool)> {
    // Normalise both significands to MSB = bit 62, so a larger exponent
    // means a larger magnitude.
    let norm = |m: u64, e: i32| {
        let s = m.leading_zeros() - 1;
        (m << s, e - s as i32)
    };
    let (ma, ea) = norm(ma, ea);
    let (mb, eb) = norm(mb, eb);
    let ((s_big, m_big, e_big), (s_small, m_small, e_small)) = if (ea, ma) >= (eb, mb) {
        ((sa, ma, ea), (sb, mb, eb))
    } else {
        ((sb, mb, eb), (sa, ma, ea))
    };
    let d = (e_big - e_small) as u32;
    let (big, small, exp, sticky) = if d <= 64 {
        ((m_big as u128) << d, m_small as u128, e_small, false)
    } else {
        // Align on 2^(e_big - 64); the bits of `small` shifted out below
        // that become the sticky bit.
        let s = d - 64;
        let (sm, st) = if s >= 64 {
            (0, true)
        } else {
            (m_small >> s, m_small & ((1u64 << s) - 1) != 0)
        };
        ((m_big as u128) << 64, sm as u128, e_big - 64, st)
    };
    if s_big == s_small {
        Some((s_big, big + small, exp, sticky))
    } else if big == small && !sticky {
        None
    } else {
        // big - (small + st) = (big - small - 1) + (1 - st) for st in (0, 1).
        let sig = big - small - sticky as u128;
        Some((s_big, sig, exp, sticky))
    }
}

// ---------------------------------------------------------------------------
// Fast-path helpers (RN, FZ = 0, DN = 0)
// ---------------------------------------------------------------------------

/// Zero or normal (finite, not denormal).
#[inline(always)]
fn fast_in(x: u32) -> bool {
    let e = (x >> 23) & 0xFF;
    e != 0xFF && (e != 0 || x & 0x7FFF_FFFF == 0)
}

/// Normal with a biased exponent of at least 2: neither tiny before
/// rounding nor overflowed.
#[inline(always)]
fn fast_out(x: u32) -> bool {
    let e = (x >> 23) & 0xFF;
    (2..0xFF).contains(&e)
}

#[inline(always)]
fn is_zero_bits(x: u32) -> bool {
    x & 0x7FFF_FFFF == 0
}

// ---------------------------------------------------------------------------
// Arithmetic
// ---------------------------------------------------------------------------

/// FPAdd (single precision, FPSCR-controlled).
#[inline]
pub fn add(fpscr: &mut u32, a: u32, b: u32) -> u32 {
    if *fpscr & SLOW_CONTROLS == 0 && fast_in(a) && fast_in(b) {
        let (x, y) = (f32::from_bits(a), f32::from_bits(b));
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

/// FPSub (single precision, FPSCR-controlled).
#[inline]
pub fn sub(fpscr: &mut u32, a: u32, b: u32) -> u32 {
    if *fpscr & SLOW_CONTROLS == 0 && fast_in(a) && fast_in(b) {
        // x - y == x + (-y) bit for bit, NaNs excluded.
        return add(fpscr, a, b ^ 0x8000_0000);
    }
    addsub_slow(fpscr, a, b, true)
}

fn addsub_slow(fpscr: &mut u32, a: u32, b: u32, negate_b: bool) -> u32 {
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
        (Kind::Zero, _) => round32(fpscr, ub.sign, ub.sig as u128, ub.exp, false),
        (_, Kind::Zero) => round32(fpscr, ua.sign, ua.sig as u128, ua.exp, false),
        _ => match add_core(
            ua.sign,
            ua.sig as u64,
            ua.exp,
            ub.sign,
            ub.sig as u64,
            ub.exp,
        ) {
            None => exact_zero(*fpscr),
            Some((s, sig, e, st)) => round32(fpscr, s, sig, e, st),
        },
    }
}

/// FPMul (single precision, FPSCR-controlled).
#[inline]
pub fn mul(fpscr: &mut u32, a: u32, b: u32) -> u32 {
    if *fpscr & SLOW_CONTROLS == 0 && fast_in(a) && fast_in(b) {
        let (x, y) = (f32::from_bits(a), f32::from_bits(b));
        let p = x * y;
        let r = p.to_bits();
        if fast_out(r) {
            // The f64 product of two floats is exact.
            if *fpscr & IXC == 0 && (x as f64) * (y as f64) != p as f64 {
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

fn mul_slow(fpscr: &mut u32, a: u32, b: u32) -> u32 {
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
            round32(fpscr, sign, sig, ua.exp + ub.exp, false)
        }
    }
}

/// FPDiv (single precision, FPSCR-controlled).
#[inline]
pub fn div(fpscr: &mut u32, a: u32, b: u32) -> u32 {
    if *fpscr & SLOW_CONTROLS == 0 && fast_in(a) && fast_in(b) && !is_zero_bits(b) {
        let (x, y) = (f32::from_bits(a), f32::from_bits(b));
        let q = x / y;
        let r = q.to_bits();
        if fast_out(r) {
            // q * y is exact in f64, and equals x iff x / y == q exactly.
            if *fpscr & IXC == 0 && (q as f64) * (y as f64) != x as f64 {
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

fn div_slow(fpscr: &mut u32, a: u32, b: u32) -> u32 {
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
            let n = (ua.sig as u128) << 64;
            let d = ub.sig as u128;
            let (q, rem) = (n / d, n % d);
            round32(fpscr, sign, q, ua.exp - ub.exp - 64, rem != 0)
        }
    }
}

/// FPSqrt (single precision, FPSCR-controlled).
#[inline]
pub fn sqrt(fpscr: &mut u32, a: u32) -> u32 {
    if *fpscr & SLOW_CONTROLS == 0 && fast_in(a) && (a >> 31 == 0 || is_zero_bits(a)) {
        if is_zero_bits(a) {
            return a; // sqrt(+-0) = +-0
        }
        let x = f32::from_bits(a);
        let s = x.sqrt();
        // (s * s) is exact in f64 and equals x iff the root is exact.
        if *fpscr & IXC == 0 && (s as f64) * (s as f64) != x as f64 {
            *fpscr |= IXC;
        }
        return s.to_bits();
    }
    sqrt_slow(fpscr, a)
}

fn sqrt_slow(fpscr: &mut u32, a: u32) -> u32 {
    let u = unpack(fpscr, a);
    match u.kind {
        Kind::QNaN | Kind::SNaN => process_nan(fpscr, &u, a),
        Kind::Zero => zero(u.sign),
        Kind::Inf if !u.sign => inf(false),
        _ if u.sign => invalid(fpscr),
        _ => {
            let (mut m, mut e) = (u.sig as u128, u.exp);
            if e & 1 != 0 {
                m <<= 1;
                e -= 1;
            }
            // sqrt(m * 2^e) = sqrt(m * 2^100) * 2^(e/2 - 50).
            let x = m << 100;
            let r = x.isqrt();
            round32(fpscr, false, r, e / 2 - 50, r * r != x)
        }
    }
}

/// FPMulAdd(addend, op1, op2) = addend + op1 * op2 with a single rounding
/// (single precision, FPSCR-controlled).
#[inline]
pub fn mul_add(fpscr: &mut u32, addend: u32, a: u32, b: u32) -> u32 {
    if *fpscr & SLOW_CONTROLS == 0 && fast_in(addend) && fast_in(a) && fast_in(b) {
        // The product needs at most 48 bits. Both it and the TwoSum
        // residual are within the normal f64 range unless zero.
        let p = f32::from_bits(a) as f64 * f32::from_bits(b) as f64;
        let c = f32::from_bits(addend) as f64;
        let s = p + c;
        let r = s as f32;
        if fast_out(r.to_bits()) {
            let bp = s - p;
            let err = (p - (s - bp)) + (c - bp);
            let discarded = f32_discarded_bits(s);
            // Only a rounded sum exactly on a tie can double-round.
            if err != 0.0 && discarded == 1 << 28 {
                return mul_add_slow(fpscr, addend, a, b);
            }
            if err != 0.0 || discarded != 0 {
                *fpscr |= IXC;
            }
            return r.to_bits();
        }
    }
    mul_add_slow(fpscr, addend, a, b)
}

// After fast_out, s is a normal f64 in the f32 normal range. Its own
// binade sets the f32 grid, including the upper neighbour at a power of
// two. Narrowing drops 52 - 23 bits, so zero means exact and 1 << 28
// means exactly halfway between adjacent grid points.
#[inline]
fn f32_discarded_bits(s: f64) -> u64 {
    s.to_bits() & ((1 << 29) - 1)
}

#[inline(never)]
fn mul_add_slow(fpscr: &mut u32, addend: u32, a: u32, b: u32) -> u32 {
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
        round32(fpscr, uc.sign, uc.sig as u128, uc.exp, false)
    } else {
        let pm = ua.sig as u64 * ub.sig as u64;
        let pe = ua.exp + ub.exp;
        if uc.kind == Kind::Zero {
            return round32(fpscr, sp, pm as u128, pe, false);
        }
        match add_core(uc.sign, uc.sig as u64, uc.exp, sp, pm, pe) {
            None => exact_zero(*fpscr),
            Some((s, sig, e, st)) => round32(fpscr, s, sig, e, st),
        }
    }
}

/// FPCompare: the NZCV nibble (`0b1000` less, `0b0110` equal, `0b0010`
/// greater, `0b0011` unordered). IOC on a signalling NaN, or on any NaN
/// when `quiet_nan_exc` (VCMPE).
#[inline]
pub fn compare(fpscr: &mut u32, a: u32, b: u32, quiet_nan_exc: bool) -> u32 {
    let (x, y) = (f32::from_bits(a), f32::from_bits(b));
    if (*fpscr & FZ == 0 || !(x.is_subnormal() || y.is_subnormal()))
        && let Some(order) = x.partial_cmp(&y)
    {
        return comparison_nzcv(order);
    }
    compare_slow(fpscr, a, b, quiet_nan_exc)
}

#[inline(never)]
fn compare_slow(fpscr: &mut u32, a: u32, b: u32, quiet_nan_exc: bool) -> u32 {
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

#[inline]
pub(super) fn comparison_nzcv(order: core::cmp::Ordering) -> u32 {
    match order {
        core::cmp::Ordering::Less => 0b1000,
        core::cmp::Ordering::Equal => 0b0110,
        core::cmp::Ordering::Greater => 0b0010,
    }
}

/// Numeric order of two non-NaN unpacked values (zeros of either sign are
/// equal; flushed denormals are zeros).
fn cmp_values(a: &Unp, b: &Unp) -> core::cmp::Ordering {
    // Signed key, monotonic in the value: the magnitude is the IEEE
    // single-precision encoding (exp:frac), which is monotonic in |x|.
    fn key(u: &Unp) -> i64 {
        let mag: i64 = match u.kind {
            Kind::Zero => 0,
            Kind::Inf => 0xFF << 23,
            // Denormal: sig < 2^23 at exp -149; normal: implicit bit set.
            _ if u.sig < 0x0080_0000 => u.sig as i64,
            _ => (((u.exp + 150) as i64) << 23) | (u.sig as i64 & 0x7F_FFFF),
        };
        if u.sign { -mag } else { mag }
    }
    key(a).cmp(&key(b))
}

// ---------------------------------------------------------------------------
// Conversions
// ---------------------------------------------------------------------------

/// Round `(-1)^sign * sig * 2^exp` to an integer: `(RoundDown + round_up,
/// inexact)` per FPToFixed / FPRoundInt. `|result| < 2^127`, saturating
/// callers clamp far-out values before calling.
fn round_to_int(sign: bool, sig: u32, exp: i32, rnd: Rounding) -> (i128, bool) {
    let n = if sign { -(sig as i128) } else { sig as i128 };
    if exp >= 0 {
        return (n << exp.min(100), false);
    }
    // |n| < 2^24, so beyond 30 fraction bits the classification no longer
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

// Both input formats and all 32-bit integer bounds are exact in f64.
// Saturation takes priority over IXC, even for a fractional input.
#[inline]
pub(super) fn to_int32(fpscr: &mut u32, x: f64, unsigned: bool, rnd: Rounding) -> Option<u32> {
    let t = match rnd {
        Rounding::Zero => x.trunc(),
        Rounding::TiesEven => x.round_ties_even(),
        _ => return None,
    };
    let bits = if unsigned {
        if !(0.0..=u32::MAX as f64).contains(&t) {
            return None;
        }
        t as u64 as u32
    } else {
        if !(i32::MIN as f64..=i32::MAX as f64).contains(&t) {
            return None;
        }
        t as i64 as i32 as u32
    };
    if t != x {
        *fpscr |= IXC;
    }
    Some(bits)
}

/// FPToFixed(op, M = `size`, `fbits`, `unsigned`, `rnd`) with the result
/// zero-/sign-extended to 32 bits as VCVT writes it. NaN → 0 (IOC),
/// out-of-range → saturated (IOC, no IXC), otherwise IXC when inexact.
#[inline(never)]
pub fn to_fixed(
    fpscr: &mut u32,
    bits: u32,
    fbits: u8,
    size: u8,
    unsigned: bool,
    rnd: Rounding,
) -> u32 {
    let x = f32::from_bits(bits);
    if fbits == 0
        && size == 32
        && x.is_finite()
        && (*fpscr & FZ == 0 || !x.is_subnormal())
        && let Some(result) = to_int32(fpscr, x as f64, unsigned, rnd)
    {
        return result;
    }
    to_fixed_slow(fpscr, bits, fbits, size, unsigned, rnd)
}

#[inline(never)]
fn to_fixed_slow(
    fpscr: &mut u32,
    bits: u32,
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

/// FixedToFP(operand<size-1:0>, 32, `fbits`, `unsigned`, `rnd`).
#[inline(never)]
pub fn fixed_to_fp(
    fpscr: &mut u32,
    bits: u32,
    fbits: u8,
    size: u8,
    unsigned: bool,
    rnd: Rounding,
) -> u32 {
    if fbits == 0 && size == 32 && rnd == Rounding::TiesEven {
        let v = if unsigned {
            bits as i64
        } else {
            bits as i32 as i64
        };
        let r = v as f32;
        if r as f64 != v as f64 {
            *fpscr |= IXC;
        }
        return r.to_bits();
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
) -> u32 {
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
        Fmt::Single,
        v < 0,
        v.unsigned_abs() as u128,
        -(fbits as i32),
        false,
        rnd,
    )
}

/// FPRoundInt(op, `rnd`, `exact`): VRINT*. Only VRINTX (`exact`) signals
/// Inexact.
pub fn round_int(fpscr: &mut u32, bits: u32, rnd: Rounding, exact: bool) -> u32 {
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
                // |int_result| <= 2^24: exact, no flags.
                let rm = Rounding::from_fpscr(*fpscr);
                round(
                    fpscr,
                    Fmt::Single,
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

/// FPConvert single → half (VCVTB/VCVTT .F16.F32): FPSCR rounding, FZ on
/// the input, DN, AHP.
pub fn f32_to_f16(fpscr: &mut u32, bits: u32) -> u16 {
    let u = unpack(fpscr, bits);
    let ahp = *fpscr & AHP != 0;
    let sign = (u.sign as u16) << 15;
    match u.kind {
        Kind::QNaN | Kind::SNaN => {
            if u.kind == Kind::SNaN || ahp {
                *fpscr |= IOC;
            }
            if ahp {
                sign
            } else if *fpscr & DN != 0 {
                0x7E00
            } else {
                sign | 0x7E00 | ((bits >> 13) & 0x1FF) as u16
            }
        }
        Kind::Inf if ahp => {
            *fpscr |= IOC;
            sign | 0x7FFF
        }
        Kind::Inf => sign | 0x7C00,
        Kind::Zero => sign,
        Kind::Finite => {
            let rnd = Rounding::from_fpscr(*fpscr);
            round(fpscr, Fmt::Half, u.sign, u.sig as u128, u.exp, false, rnd) as u16
        }
    }
}

/// FPConvert half → single (VCVTB/VCVTT .F32.F16): exact; DN and AHP
/// apply, FZ does not.
pub fn f16_to_f32(fpscr: &mut u32, h: u16) -> u32 {
    let u = unpack16(*fpscr, h);
    match u.kind {
        Kind::QNaN | Kind::SNaN => {
            if u.kind == Kind::SNaN {
                *fpscr |= IOC;
            }
            if *fpscr & DN != 0 {
                DEFAULT_NAN
            } else {
                zero(u.sign) | 0x7FC0_0000 | (((h & 0x1FF) as u32) << 13)
            }
        }
        Kind::Inf => inf(u.sign),
        Kind::Zero => zero(u.sign),
        Kind::Finite => {
            let rnd = Rounding::from_fpscr(*fpscr);
            round(fpscr, Fmt::Single, u.sign, u.sig as u128, u.exp, false, rnd)
        }
    }
}

/// FPMaxNum / FPMinNum (VMAXNM / VMINNM): a lone quiet NaN operand is
/// replaced by the infinity that loses; then FPMax / FPMin (NaN
/// processing, max(+0, -0) = +0, min(+0, -0) = -0, FZ flushing).
pub fn max_min_num(fpscr: &mut u32, a: u32, b: u32, min: bool) -> u32 {
    let is_qnan = |x: u32| x & 0x7FFF_FFFF > 0x7F80_0000 && x & QUIET != 0;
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
pub(super) mod tests {
    use super::*;

    use proptest::prelude::*;

    fn operand() -> impl Strategy<Value = u32> {
        prop_oneof![
            any::<u32>(),
            (
                any::<u32>(),
                prop::sample::select(vec![0u32, 1, 2, 253, 254, 255])
            )
                .prop_map(|(bits, exp)| (bits & 0x807f_ffff) | (exp << 23)),
        ]
    }

    pub fn initial_fpscr() -> impl Iterator<Item = u32> {
        [0, FZ, DN, 1 << 22, 2 << 22, RMODE_MASK]
            .into_iter()
            .flat_map(|control| {
                [0, IXC, 0xa000_0000 | AHP | DZC, FPSCR_MASK & !SLOW_CONTROLS]
                    .map(|flags| control | flags)
            })
    }

    pub fn check_conversion<I: Copy + core::fmt::LowerHex, O: Eq + core::fmt::Debug>(
        bits: I,
        fast: fn(&mut u32, I, u8, u8, bool, Rounding) -> O,
        slow: fn(&mut u32, I, u8, u8, bool, Rounding) -> O,
    ) {
        for initial in initial_fpscr() {
            for unsigned in [false, true] {
                for rnd in [
                    Rounding::Zero,
                    Rounding::TiesEven,
                    Rounding::from_fpscr(initial),
                    Rounding::TiesAway,
                ] {
                    let (mut actual, mut expected) = (initial, initial);
                    assert_eq!(
                        (fast(&mut actual, bits, 0, 32, unsigned, rnd), actual),
                        (slow(&mut expected, bits, 0, 32, unsigned, rnd), expected),
                        "{bits:x}, unsigned={unsigned}, {rnd:?}, FPSCR={initial:08x}"
                    );
                }
            }
        }
    }

    pub const INT_CASES: [u32; 8] = [
        0,
        1,
        u32::MAX,
        i32::MIN as u32,
        i32::MAX as u32,
        (1 << 24) + 1,
        (1 << 24) + 3,
        (-(1 << 24) - 1i32) as u32,
    ];

    pub const FLOAT_CASES: [f64; 13] = [
        i32::MIN as f64 - 0.5,
        i32::MIN as f64,
        i32::MAX as f64,
        i32::MAX as f64 + 0.5,
        2147483648.0,
        u32::MAX as f64,
        4294967296.0,
        -1.0,
        -0.5,
        -0.0,
        0.5,
        1.5,
        2.5,
    ];

    #[test]
    fn conversions_at_integer_boundaries() {
        for bits in INT_CASES {
            check_conversion(bits, fixed_to_fp, fixed_to_fp_slow);
        }
        for x in FLOAT_CASES.map(|v| v as f32).into_iter().chain([
            f32::MIN_POSITIVE,
            f32::MAX,
            f32::MIN,
            f32::NAN,
            f32::from_bits(0x7f80_0001),
        ]) {
            for v in [x.next_down(), x, x.next_up()] {
                check_conversion(v.to_bits(), to_fixed, to_fixed_slow);
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(1024))]
        #[test]
        fn conversions_match_integer_model(x in any::<u32>(), i in any::<u32>()) {
            check_conversion(x, to_fixed, to_fixed_slow);
            check_conversion(i, fixed_to_fp, fixed_to_fp_slow);
        }
    }

    fn check_mul_add(c: u32, a: u32, b: u32) {
        for initial in initial_fpscr() {
            let (mut actual, mut expected) = (initial, initial);
            assert_eq!(
                (mul_add(&mut actual, c, a, b), actual),
                (mul_add_slow(&mut expected, c, a, b), expected),
                "{c:08x} + {a:08x} * {b:08x}, FPSCR={initial:08x}"
            );
        }
    }

    fn check_compare(a: u32, b: u32) {
        for initial in initial_fpscr() {
            for signaling in [false, true] {
                let (mut actual, mut expected) = (initial, initial);
                assert_eq!(
                    (compare(&mut actual, a, b, signaling), actual),
                    (compare_slow(&mut expected, a, b, signaling), expected),
                    "{a:08x}, {b:08x}, signaling={signaling}, FPSCR={initial:08x}"
                );
            }
        }
    }

    fn is_f32_midpoint(s: f64, r: f32) -> bool {
        if s == r as f64 {
            return false;
        }
        // Spacing is asymmetric at powers of two. next_up/down also account
        // for reversed negative encodings and the signed-zero boundary.
        let neighbour = if s > r as f64 {
            r.next_up()
        } else {
            r.next_down()
        };
        neighbour.is_finite() && s == (r as f64 + neighbour as f64) * 0.5
    }

    fn check_f32_rounding(s: f64) {
        let r = s as f32;
        if fast_out(r.to_bits()) {
            let discarded = f32_discarded_bits(s);
            assert_eq!(discarded == 1 << 28, is_f32_midpoint(s, r), "{s:?}");
            assert_eq!(discarded == 0, r as f64 == s, "{s:?}");
        }
    }

    #[test]
    fn f32_rounding_at_binade_boundaries() {
        let powers = (2..=254).map(|exp| f32::from_bits(exp << 23));
        for grid in powers.flat_map(|x| [x.next_down(), x]).chain([f32::MAX]) {
            for x in [grid, -grid] {
                check_f32_rounding(x as f64);
                for neighbour in [x.next_down(), x.next_up()] {
                    let y = if neighbour.is_finite() {
                        neighbour as f64
                    } else {
                        2f64.powi(128).copysign(x as f64)
                    };
                    let mid = (x as f64 + y) * 0.5;
                    for s in [mid.next_down(), mid, mid.next_up()] {
                        check_f32_rounding(s);
                    }
                }
            }
        }
    }

    proptest! {
        #[test]
        fn f32_rounding_near_grid(bits in any::<u32>(), offset in 0u64..=1 << 29) {
            let grid = f32::from_bits(bits);
            prop_assume!(fast_out(bits));
            let centre = (grid as f64).to_bits();
            for delta in [offset, 1 << 28] {
                check_f32_rounding(f64::from_bits(centre - delta));
                check_f32_rounding(f64::from_bits(centre + delta));
            }
        }

        #[test]
        fn arithmetic_matches_integer_model(c in operand(), a in operand(), b in operand()) {
            check_mul_add(c, a, b);
            check_compare(a, b);
        }
    }

    #[test]
    fn mul_add_at_midpoints() {
        // 1.5 * (1 + odd * 2^-23) puts the product halfway between
        // floats, with either parity below. 31 * 1082401 = 2^25 - 1
        // gives the midpoint immediately below 2, where spacing changes.
        for (a, b) in [
            (f(1.5), f(1.0) + 1),
            (f(1.5), f(1.0) + 3),
            (f(31.0 / 16.0), f(1082401.0 / 1048576.0)),
        ] {
            for sign in [0, 1 << 31] {
                for c in [0, f(f32::MIN_POSITIVE), f(-f32::MIN_POSITIVE)] {
                    check_mul_add(c, a ^ sign, b);
                }
            }
        }
    }

    #[test]
    fn mul_add_at_range_and_precision_boundaries() {
        let tiny = f(f32::MIN_POSITIVE);
        for x in [tiny, 2 * tiny, f(1.0), f(2.0), f(f32::MAX)] {
            for a in [x - 1, x, x + 1] {
                check_mul_add(0, a, f(1.0));
                check_mul_add(x ^ (1 << 31), a, f(1.0));
                check_mul_add(tiny, a, f(1.0));
                check_mul_add(a, tiny, tiny);
            }
        }
        check_mul_add(0, f(f32::MAX), f(2.0));
        check_mul_add(0, tiny, f(1.0) - 1);
        for c in [f(0.0), f(-0.0)] {
            for a in [f(0.0), f(-0.0)] {
                check_mul_add(c, a, f(1.0));
            }
        }
    }

    #[test]
    fn compare_special_operands() {
        let values = [
            0,
            1,
            0x007f_ffff,
            f(f32::MIN_POSITIVE),
            f(1.0),
            f(f32::INFINITY),
            DEFAULT_NAN,
            0x7f80_0001,
        ]
        .into_iter()
        .flat_map(|x| [x, x | (1 << 31)]);
        for a in values.clone() {
            for b in values.clone() {
                check_compare(a, b);
            }
        }
    }

    fn f(v: f32) -> u32 {
        v.to_bits()
    }

    #[test]
    fn f16_roundtrip_is_exact_for_every_non_nan_half() {
        for h in 0u16..=0xFFFF {
            let mut fp = 0;
            let w = f16_to_f32(&mut fp, h);
            if w & 0x7FFF_FFFF > 0x7F80_0000 {
                // NaNs come back quiet with the payload top bits kept.
                assert_eq!(f32_to_f16(&mut fp, w), h | 0x0200, "{h:#06X}");
            } else {
                assert_eq!((f32_to_f16(&mut fp, w), fp), (h, 0), "{h:#06X}");
            }
        }
    }

    #[test]
    fn f32_to_f16_ties_round_to_even_in_rn() {
        // Every f32 exactly halfway between two adjacent finite halves.
        for h in 0u16..0x7BFF {
            let mut fp = 0;
            let lo = f32::from_bits(f16_to_f32(&mut fp, h));
            let hi = f32::from_bits(f16_to_f32(&mut fp, h + 1));
            let mid = (lo as f64 + hi as f64) / 2.0;
            let mid32 = mid as f32;
            assert_eq!(mid32 as f64, mid, "midpoint must be exact in f32");
            let want = if h & 1 == 0 { h } else { h + 1 };
            // Midpoints below the smallest normal half are tiny: UFC too.
            let flags = IXC | if h < 0x0400 { UFC } else { 0 };
            assert_eq!(
                (f32_to_f16(&mut fp, mid32.to_bits()), fp),
                (want, flags),
                "tie above {h:#06X}"
            );
        }
    }

    #[test]
    fn to_fixed_bounds_and_flags() {
        use Rounding::*;
        let cvt = |x: u32, size: u8, unsigned: bool, r: Rounding| {
            let mut fp = 0;
            (to_fixed(&mut fp, x, 0, size, unsigned, r), fp)
        };
        assert_eq!(cvt(f(2147483520.0), 32, false, Zero), (2147483520, 0));
        assert_eq!(cvt(f(2147483648.0), 32, false, Zero), (0x7FFF_FFFF, IOC));
        assert_eq!(cvt(f(-2147483648.0), 32, false, Zero), (0x8000_0000, 0));
        assert_eq!(cvt(f(4294967296.0), 32, true, Zero), (0xFFFF_FFFF, IOC));
        assert_eq!(cvt(f(-0.9), 32, true, Zero), (0, IXC));
        assert_eq!(cvt(f(-32768.5), 16, false, Zero), (0xFFFF_8000, IXC));
        assert_eq!(cvt(f(-32768.5), 16, false, MinusInf), (0xFFFF_8000, IOC));
        assert_eq!(cvt(f(65535.5), 16, true, TiesEven), (0xFFFF, IOC));
    }

    #[test]
    fn far_operand_becomes_a_sticky_bit() {
        // 1.0 - 2^-100: the subtrahend lies far below the rounding point.
        let mut fp = RMODE_MASK; // RZ
        let r = add(&mut fp, f(1.0), f(-(2f32.powi(-100))));
        assert_eq!((r, fp), (0x3F7F_FFFF, RMODE_MASK | IXC));
        let mut fp = 0; // RN
        let r = add(&mut fp, f(1.0), f(-(2f32.powi(-100))));
        assert_eq!((r, fp), (f(1.0), IXC));
    }
}
