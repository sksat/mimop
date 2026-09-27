//! Independent reference model of the Armv8-M DSP extension instructions,
//! transcribed from the ARMv8-M Architecture Reference Manual (DDI0553)
//! pseudocode. Shared by `tests/dsp_isa.rs` (proptests) and
//! `tests/dsp_e2e.rs` (firmware result checks).
//!
//! Deliberately written without the emulator's helpers: every function
//! works on `i64` / `i128` "infinite precision" integers exactly like the
//! pseudocode's `integer` type, and extracts bit slices with [`bits`].

#![allow(dead_code)]

/// `x<hi:lo>` as an unsigned value.
pub fn bits(x: u32, hi: u32, lo: u32) -> u32 {
    let w = hi - lo + 1;
    if w == 32 {
        x
    } else {
        (x >> lo) & ((1u32 << w) - 1)
    }
}

/// `UInt(x<hi:lo>)`.
pub fn uint(x: u32, hi: u32, lo: u32) -> i64 {
    bits(x, hi, lo) as i64
}

/// `SInt(x<hi:lo>)`.
pub fn sint(x: u32, hi: u32, lo: u32) -> i64 {
    let w = hi - lo + 1;
    let v = bits(x, hi, lo) as i64;
    if v & (1 << (w - 1)) != 0 {
        v - (1 << w)
    } else {
        v
    }
}

/// `SignedSatQ(i, N)` → (result as integer, saturated).
pub fn signed_sat_q(i: i64, n: u32) -> (i64, bool) {
    let max = (1i64 << (n - 1)) - 1;
    let min = -(1i64 << (n - 1));
    if i > max {
        (max, true)
    } else if i < min {
        (min, true)
    } else {
        (i, false)
    }
}

/// `UnsignedSatQ(i, N)` → (result as integer, saturated).
pub fn unsigned_sat_q(i: i64, n: u32) -> (i64, bool) {
    let max = (1i64 << n) - 1;
    if i > max {
        (max, true)
    } else if i < 0 {
        (0, true)
    } else {
        (i, false)
    }
}

/// Low `w` bits of an integer, as the pseudocode's `x<w-1:0>`.
fn low(i: i64, w: u32) -> u32 {
    (i as u64 & ((1u64 << w) - 1)) as u32
}

// --- Parallel add / subtract ---------------------------------------------

/// Result of a parallel add/subtract: Rd and the new GE value (callers
/// pass the old GE through for the forms that do not write it).
pub fn parallel(mnemonic: &str, n: u32, m: u32, ge_in: u8) -> (u32, u8) {
    let (prefix, op) = split_parallel(mnemonic);
    let signed = matches!(prefix, "s" | "q" | "sh");
    let x = |v: u32, hi: u32, lo: u32| {
        if signed {
            sint(v, hi, lo)
        } else {
            uint(v, hi, lo)
        }
    };

    // Lanes: (value, lane width, is-an-addition) from low to high.
    let lanes: Vec<(i64, u32, bool)> = match op {
        "add16" => vec![
            (x(n, 15, 0) + x(m, 15, 0), 16, true),
            (x(n, 31, 16) + x(m, 31, 16), 16, true),
        ],
        "sub16" => vec![
            (x(n, 15, 0) - x(m, 15, 0), 16, false),
            (x(n, 31, 16) - x(m, 31, 16), 16, false),
        ],
        // ASX: diff = n.lo - m.hi goes low, sum = n.hi + m.lo goes high.
        "asx" => vec![
            (x(n, 15, 0) - x(m, 31, 16), 16, false),
            (x(n, 31, 16) + x(m, 15, 0), 16, true),
        ],
        // SAX: sum = n.lo + m.hi goes low, diff = n.hi - m.lo goes high.
        "sax" => vec![
            (x(n, 15, 0) + x(m, 31, 16), 16, true),
            (x(n, 31, 16) - x(m, 15, 0), 16, false),
        ],
        "add8" => (0..4)
            .map(|k| (x(n, 8 * k + 7, 8 * k) + x(m, 8 * k + 7, 8 * k), 8, true))
            .collect(),
        "sub8" => (0..4)
            .map(|k| (x(n, 8 * k + 7, 8 * k) - x(m, 8 * k + 7, 8 * k), 8, false))
            .collect(),
        _ => panic!("unknown parallel op {mnemonic}"),
    };

    let mut rd = 0u32;
    let mut ge = 0u8;
    let mut pos = 0u32;
    for (i, &(v, w, is_add)) in lanes.iter().enumerate() {
        let lane = match prefix {
            "s" | "u" => low(v, w),
            "q" => low(signed_sat_q(v, w).0, w),
            "uq" => low(unsigned_sat_q(v, w).0, w),
            "sh" | "uh" => low(v >> 1, w),
            _ => unreachable!(),
        };
        rd |= lane << pos;
        let set = match prefix {
            "s" => v >= 0,
            "u" if is_add => v >= 1 << w,
            "u" => v >= 0,
            _ => false,
        };
        if set {
            // 16-bit lanes own two GE bits, 8-bit lanes one.
            let per = if w == 16 { 0b11 } else { 0b1 };
            ge |= per << (i * (4 / lanes.len()));
        }
        pos += w;
    }
    let writes_ge = matches!(prefix, "s" | "u");
    (rd, if writes_ge { ge } else { ge_in })
}

fn split_parallel(mn: &str) -> (&str, &str) {
    for p in ["uq", "uh", "sh", "q", "s", "u"] {
        if let Some(rest) = mn.strip_prefix(p)
            && matches!(rest, "add16" | "sub16" | "asx" | "sax" | "add8" | "sub8")
        {
            return (p, rest);
        }
    }
    panic!("not a parallel add/subtract mnemonic: {mn}");
}

/// Every parallel add/subtract mnemonic (6 prefixes x 6 operations).
pub const PARALLEL_MNEMONICS: [&str; 36] = [
    "sadd16", "sasx", "ssax", "ssub16", "sadd8", "ssub8", "qadd16", "qasx", "qsax", "qsub16",
    "qadd8", "qsub8", "shadd16", "shasx", "shsax", "shsub16", "shadd8", "shsub8", "uadd16", "uasx",
    "usax", "usub16", "uadd8", "usub8", "uqadd16", "uqasx", "uqsax", "uqsub16", "uqadd8", "uqsub8",
    "uhadd16", "uhasx", "uhsax", "uhsub16", "uhadd8", "uhsub8",
];

// --- Saturating arithmetic --------------------------------------------------

/// QADD/QSUB/QDADD/QDSUB Rd, Rm, Rn → (Rd, Q after).
pub fn qarith(mnemonic: &str, m: u32, n: u32, q_in: bool) -> (u32, bool) {
    let sm = m as i32 as i64;
    let sn = n as i32 as i64;
    let (r, sat) = match mnemonic {
        "qadd" => signed_sat_q(sm + sn, 32),
        "qsub" => signed_sat_q(sm - sn, 32),
        "qdadd" => {
            let (d, s1) = signed_sat_q(2 * sn, 32);
            let (r, s2) = signed_sat_q(sm + d, 32);
            (r, s1 || s2)
        }
        "qdsub" => {
            let (d, s1) = signed_sat_q(2 * sn, 32);
            let (r, s2) = signed_sat_q(sm - d, 32);
            (r, s1 || s2)
        }
        _ => panic!("{mnemonic}"),
    };
    (r as i32 as u32, q_in || sat)
}

/// SSAT16 Rd, #saturate_to (1..=16), Rn.
pub fn ssat16(n: u32, saturate_to: u32, q_in: bool) -> (u32, bool) {
    let (lo, s1) = signed_sat_q(sint(n, 15, 0), saturate_to);
    let (hi, s2) = signed_sat_q(sint(n, 31, 16), saturate_to);
    (low(lo, 16) | (low(hi, 16) << 16), q_in || s1 || s2)
}

/// USAT16 Rd, #saturate_to (0..=15), Rn.
pub fn usat16(n: u32, saturate_to: u32, q_in: bool) -> (u32, bool) {
    let (lo, s1) = unsigned_sat_q(sint(n, 15, 0), saturate_to);
    let (hi, s2) = unsigned_sat_q(sint(n, 31, 16), saturate_to);
    (low(lo, 16) | (low(hi, 16) << 16), q_in || s1 || s2)
}

// --- SEL / USAD8 / packing / extends ------------------------------------

pub fn sel(n: u32, m: u32, ge: u8) -> u32 {
    let mut r = 0;
    for k in 0..4 {
        let src = if ge & (1 << k) != 0 { n } else { m };
        r |= bits(src, 8 * k + 7, 8 * k) << (8 * k);
    }
    r
}

pub fn usada8(n: u32, m: u32, a: u32) -> u32 {
    let mut sum: i64 = uint(a, 31, 0);
    for k in 0..4 {
        sum += (uint(n, 8 * k + 7, 8 * k) - uint(m, 8 * k + 7, 8 * k)).abs();
    }
    low(sum, 32)
}

pub fn usad8(n: u32, m: u32) -> u32 {
    usada8(n, m, 0)
}

/// PKHBT Rd, Rn, Rm, LSL #sh (sh 0..=31).
pub fn pkhbt(n: u32, m: u32, sh: u32) -> u32 {
    let operand2 = ((m as u64) << sh) as u32;
    (bits(operand2, 31, 16) << 16) | bits(n, 15, 0)
}

/// PKHTB Rd, Rn, Rm, ASR #sh (sh 1..=32).
pub fn pkhtb(n: u32, m: u32, sh: u32) -> u32 {
    let operand2 = low((m as i32 as i64) >> sh, 32);
    (bits(n, 31, 16) << 16) | bits(operand2, 15, 0)
}

fn ror(x: u32, r: u32) -> u32 {
    if r == 0 {
        x
    } else {
        (x >> r) | (x << (32 - r))
    }
}

/// SXTAB16 (`n = Some`) / SXTB16 (`n = None`) with ROR #rot.
pub fn sxtab16(n: Option<u32>, m: u32, rot: u32) -> u32 {
    let r = ror(m, rot);
    let (a_lo, a_hi) = n.map_or((0, 0), |n| (uint(n, 15, 0), uint(n, 31, 16)));
    low(a_lo + sint(r, 7, 0), 16) | (low(a_hi + sint(r, 23, 16), 16) << 16)
}

/// UXTAB16 (`n = Some`) / UXTB16 (`n = None`) with ROR #rot.
pub fn uxtab16(n: Option<u32>, m: u32, rot: u32) -> u32 {
    let r = ror(m, rot);
    let (a_lo, a_hi) = n.map_or((0, 0), |n| (uint(n, 15, 0), uint(n, 31, 16)));
    low(a_lo + uint(r, 7, 0), 16) | (low(a_hi + uint(r, 23, 16), 16) << 16)
}

// --- Multiplies ---------------------------------------------------------

fn half(x: u32, top: bool) -> i64 {
    if top { sint(x, 31, 16) } else { sint(x, 15, 0) }
}

/// SMLA<x><y> (`a = Some`) / SMUL<x><y> (`a = None`) → (Rd, Q after).
pub fn smla_xy(
    n: u32,
    m: u32,
    a: Option<u32>,
    n_top: bool,
    m_top: bool,
    q_in: bool,
) -> (u32, bool) {
    let result = half(n, n_top) * half(m, m_top) + a.map_or(0, |a| a as i32 as i64);
    let rd = low(result, 32);
    (rd, q_in || result != rd as i32 as i64)
}

/// SMLAW<y> (`a = Some`) / SMULW<y> (`a = None`) → (Rd, Q after).
pub fn smlaw(n: u32, m: u32, a: Option<u32>, m_top: bool, q_in: bool) -> (u32, bool) {
    let result = (n as i32 as i64) * half(m, m_top) + (a.map_or(0, |a| a as i32 as i64) << 16);
    let rd = low(result >> 16, 32);
    (rd, q_in || (result >> 16) != rd as i32 as i64)
}

/// SMLAL<x><y> → (RdLo, RdHi).
pub fn smlal_xy(n: u32, m: u32, lo: u32, hi: u32, n_top: bool, m_top: bool) -> (u32, u32) {
    let acc = (((hi as u64) << 32) | lo as u64) as i64 as i128;
    let result = (half(n, n_top) * half(m, m_top)) as i128 + acc;
    (result as u64 as u32, ((result as u64) >> 32) as u32)
}

fn dual_products(n: u32, m: u32, exchange: bool) -> (i64, i64) {
    let op2 = if exchange { ror(m, 16) } else { m };
    (
        sint(n, 15, 0) * sint(op2, 15, 0),
        sint(n, 31, 16) * sint(op2, 31, 16),
    )
}

/// SMLAD{X} (`a = Some`) / SMUAD{X} (`a = None`) → (Rd, Q after).
pub fn smlad(n: u32, m: u32, a: Option<u32>, exchange: bool, q_in: bool) -> (u32, bool) {
    let (p1, p2) = dual_products(n, m, exchange);
    let result = p1 + p2 + a.map_or(0, |a| a as i32 as i64);
    let rd = low(result, 32);
    (rd, q_in || result != rd as i32 as i64)
}

/// SMLSD{X} (`a = Some`) / SMUSD{X} (`a = None`) → (Rd, Q after).
pub fn smlsd(n: u32, m: u32, a: Option<u32>, exchange: bool, q_in: bool) -> (u32, bool) {
    let (p1, p2) = dual_products(n, m, exchange);
    let result = p1 - p2 + a.map_or(0, |a| a as i32 as i64);
    let rd = low(result, 32);
    (rd, q_in || result != rd as i32 as i64)
}

/// SMLALD{X} / SMLSLD{X} → (RdLo, RdHi).
pub fn smlald(n: u32, m: u32, lo: u32, hi: u32, subtract: bool, exchange: bool) -> (u32, u32) {
    let (p1, p2) = dual_products(n, m, exchange);
    let acc = (((hi as u64) << 32) | lo as u64) as i64 as i128;
    let result = if subtract { p1 - p2 } else { p1 + p2 } as i128 + acc;
    (result as u64 as u32, ((result as u64) >> 32) as u32)
}

/// SMMUL{R}, SMMLA{R} (`a = Some`, add) and SMMLS{R} (`a = Some`,
/// `subtract`): the top 32 bits of the (optionally rounded) 64-bit value.
pub fn smm(n: u32, m: u32, a: Option<u32>, subtract: bool, round: bool) -> u32 {
    let prod = (n as i32 as i128) * (m as i32 as i128);
    let acc = (a.map_or(0, |a| a as i32 as i128)) << 32;
    let mut result = if subtract { acc - prod } else { acc + prod };
    if round {
        result += 0x8000_0000;
    }
    ((result >> 32) as u64) as u32
}
