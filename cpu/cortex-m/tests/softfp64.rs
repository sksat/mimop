#[path = "support/fp_ref.rs"]
mod fp_ref;
use essiun_cortex_m::mainline::{softfp::*, softfp64 as fp};
use fp_ref::Rnd;
use proptest::prelude::*;

const SIGN: u64 = 1 << 63;
const ONE: u64 = 1.0f64.to_bits();
const INF: u64 = f64::INFINITY.to_bits();
const MIN: u64 = f64::MIN_POSITIVE.to_bits();
const FRAC: u64 = MIN - 1;

fn operand() -> impl Strategy<Value = u64> {
    let edges = vec![
        0,
        1,
        2,
        FRAC,
        MIN,
        MIN + 1,
        2 * MIN,
        ONE - 1,
        ONE,
        ONE + 1,
        INF - 1,
        INF,
    ];
    let magnitude = prop_oneof![
        5 => any::<u64>(),
        2 => 0..MIN,
        2 => (1..MIN).prop_map(|m| INF | m),
        3 => prop::sample::select(edges),
        3 => (1u64..2047, 0u64..16).prop_map(|(e, m)| e << 52 | m << 48),
        2 => (990u64..1056, any::<u64>()).prop_map(|(e, m)| e << 52 | (m & FRAC)),
    ];
    (any::<bool>(), magnitude).prop_map(|(s, x)| (x & !SIGN) | ((s as u64) << 63))
}

fn status() -> impl Strategy<Value = u32> {
    prop_oneof![
        2 => Just(0),
        1 => Just(IXC),
        4 => any::<u32>(),
        3 => any::<u32>().prop_map(|x| x & !0x9f),
    ]
}

macro_rules! check {
    ($initial:expr, $op:ident, $model:ident, $($arg:expr),+) => {{
        let (mut actual, mut expected) = ($initial, $initial);
        prop_assert_eq!(
            (fp::$op(&mut actual, $($arg),+), actual),
            (fp_ref::$model(&mut expected, $($arg),+), expected),
            "{}", stringify!($op)
        );
    }}
}

// DN must preserve both the host result and the cumulative flags.
macro_rules! host {
    ($initial:expr, $result:expr, $op:ident, $($arg:expr),+) => {{
        let (mut plain, mut dn) = ($initial, $initial | DN);
        let bits = fp::$op(&mut plain, $($arg),+);
        prop_assert_eq!(bits, ($result).to_bits(), "{}", stringify!($op));
        prop_assert_eq!(
            (bits, plain | DN),
            (fp::$op(&mut dn, $($arg),+), dn),
            "{}", stringify!($op)
        );
    }}
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4096))]

    #[test]
    fn arithmetic(f in status(), a in operand(), b in operand(), c in operand(), flag in any::<bool>()) {
        check!(f, add, add_64, a, b);
        check!(f, sub, sub_64, a, b);
        check!(f, mul, mul_64, a, b);
        check!(f, div, div_64, a, b);
        check!(f, sqrt, sqrt_64, a);
        check!(f, mul_add, mul_add_64, c, a, b);
        check!(f, compare, compare_64, a, b, flag);
        check!(f, max_min_num, max_min_num_64, a, b, flag);
    }

    #[test]
    fn cancellation(f in status(), a in MIN..INF, b in ONE..(ONE + MIN)) {
        // Multiplying by a value in [0.5, 1) avoids overflow for every a.
        let b = b - MIN;
        let c = (-f64::from_bits(a) * f64::from_bits(b)).to_bits();
        check!(f, mul_add, mul_add_64, c, a, b);
    }

    #[test]
    fn convert(f in status(), a in operand(), w in any::<u32>(), h in any::<u16>()) {
        check!(f, f64_to_f32, f64_to_f32, a);
        check!(f, f64_to_f16, f64_to_f16, a);
        check!(f, f16_to_f64, f16_to_f64, h);
        check!(f, f32_to_f64, f32_to_f64, w);
        check!(f, f32_to_f64, f32_to_f64, (a >> 32) as u32);
    }

    #[test]
    fn integers(
        f in status(), a in operand(), w in any::<u32>(), short in any::<bool>(),
        unsigned in any::<bool>(), bits in 0u8..=32, exact in any::<bool>(), mode in 0..5usize,
    ) {
        let (r, m) = [
            (Rounding::TiesEven, Rnd::TieEven),
            (Rounding::PlusInf, Rnd::PosInf),
            (Rounding::MinusInf, Rnd::NegInf),
            (Rounding::Zero, Rnd::Zero),
            (Rounding::TiesAway, Rnd::TieAway),
        ][mode];
        let size = if short { 16 } else { 32 };
        let n = bits.min(size);
        let (mut x, mut y) = (f, f);
        prop_assert_eq!(
            (fp::to_fixed(&mut x, a, n, size, unsigned, r), x),
            (fp_ref::to_fixed_64(&mut y, a, n.into(), size.into(), unsigned, m), y)
        );
        let (mut x, mut y) = (f, f);
        prop_assert_eq!(
            (fp::fixed_to_fp(&mut x, w, n, size, unsigned, r), x),
            (fp_ref::fixed_to_fp_64(&mut y, w, n.into(), size.into(), unsigned, m), y)
        );
        let (mut x, mut y) = (f, f);
        prop_assert_eq!(
            (fp::round_int(&mut x, a, r, exact), x),
            (fp_ref::round_int_64(&mut y, a, m, exact), y)
        );
    }

    #[test]
    fn host_rn_dn_invariance(
        a in prop_oneof![1 => Just(0), 8 => MIN..INF], b in MIN..INF,
        c in prop_oneof![1 => Just(0), 8 => MIN..INF], signs in 0u64..8,
    ) {
        let (a, b, c) = (a | (signs << 63), b | ((signs & 2) << 62), c | ((signs & 4) << 61));
        let (x, y, z) = (f64::from_bits(a), f64::from_bits(b), f64::from_bits(c));
        host!(0, x + y, add, a, b);
        host!(0, x - y, sub, a, b);
        host!(0, x * y, mul, a, b);
        host!(0, x / y, div, a, b);
        host!(0, x.abs().sqrt(), sqrt, a & !SIGN);
        host!(IXC, x.mul_add(y, z), mul_add, c, a, b);
        host!(0, x.mul_add(y, z), mul_add, c, a, b);
    }
}

macro_rules! vector {
    ($initial:expr, $op:ident($($arg:expr),+), $bits:expr, $flags:expr) => {{
        let mut f = $initial;
        assert_eq!(
            (fp::$op(&mut f, $($arg),+), f),
            ($bits, $initial | $flags),
            "{}", stringify!($op)
        );
    }}
}

#[test]
fn boundaries() {
    let two = 2.0f64.to_bits();
    vector!(0, add(ONE, 970 << 52), ONE, IXC);
    vector!(0, add(ONE, 971 << 52), ONE + 1, 0);
    for mode in 0..4 {
        vector!(
            mode << 22,
            mul(INF - 1, two),
            if mode < 2 { INF } else { INF - 1 },
            OFC | IXC
        );
        vector!(
            mode << 22,
            mul_add(SIGN | two, two, ONE),
            if mode == 2 { SIGN } else { 0 },
            0
        );
    }
    vector!(0, div(1, two), 0, UFC | IXC);
    vector!(FZ, div(1, two), 0, IDC);
    vector!(FZ, div(MIN, two), 0, UFC);
    vector!(0, mul(MIN, ONE - 1), MIN, UFC | IXC);
    vector!(0, f64_to_f32(0xfff4_0000_0000_0001), 0xffe0_0000, IOC);
    vector!(FZ, f32_to_f64(1), 0, IDC);
    vector!(AHP, f64_to_f16(INF), 0x7fff, IOC);
    vector!(0, compare(INF | (1 << 51), ONE, true), 3, IOC);
    // The product exceeds the addend by a factor of 2^1100.
    vector!(1 << 22, mul_add(1, 1049 << 52, ONE), (1049 << 52) + 1, IXC);
    vector!(
        RMODE_MASK,
        mul_add(SIGN | 1, 1049 << 52, ONE),
        (1049 << 52) - 1,
        IXC
    );
    // (1+2^-52)(1-2^-52) - 1 leaves only the lowest product bit.
    vector!(
        0,
        mul_add(SIGN | ONE, ONE + 1, ONE - 2),
        SIGN | (919 << 52),
        0
    );
}

#[test]
fn residuals_below_the_smallest_subnormal() {
    let x = 4 * MIN;
    vector!(0, mul(x + 1, ONE + 1), x + 2, IXC);
    vector!(0, div(x, ONE + 1), x - 2, IXC);
    vector!(0, sqrt(MIN + 2), (512 << 52) + 1, IXC);
}

#[test]
fn conversion_boundaries() {
    // One f64 ulp above a half midpoint would be lost via f32.
    vector!(0, f64_to_f16(ONE + (1 << 41) + 1), 0x3c01, IXC);
    vector!(FZ, f64_to_f16(999 << 52), 1, 0);
    vector!(FZ, f16_to_f64(1), 999 << 52, 0);
    vector!(FZ, f64_to_f32(SIGN | (874 << 52)), 0x8000_0000, UFC);
    vector!(0, f64_to_f32(874 << 52), 1, 0);
    vector!(DN, f32_to_f64(0xff80_0001), fp::DEFAULT_NAN, IOC);
    vector!(AHP | DN, f64_to_f16(SIGN | fp::DEFAULT_NAN), 0x8000, IOC);
    vector!(AHP, f16_to_f64(0x7c00), 1039 << 52, 0);
}

#[test]
fn smallest_subnormal_times_predecessor_of_one_rounds_up() {
    // 2^-1074 * (1 - 2^-53) is tiny and inexact. RP rounds back to 2^-1074.
    let rp = 1 << 22;
    let b = 0x3fef_ffff_ffff_ffff;
    let mut f = rp;
    assert_eq!((fp_ref::mul_64(&mut f, 1, b), f), (1, rp | UFC | IXC));
    vector!(rp, add(1, b), ONE, IXC);
    vector!(rp, sub(1, b), SIGN | (b - 1), IXC);
    vector!(rp, mul(1, b), 1, UFC | IXC);
    vector!(rp, div(1, b), 2, UFC | IXC);
    vector!(rp, sqrt(1), 486 << 52, 0);
    vector!(rp, compare(1, b, false), 0b1000, 0);
    vector!(rp, max_min_num(1, b, false), b, 0);
    vector!(rp, mul_add(0, 1, b), 1, UFC | IXC);
}
