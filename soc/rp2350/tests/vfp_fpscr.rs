//! FPSCR fidelity for the Cortex-M33 FPU (FPv5-SP-D16): RMode, FZ, DN, AHP
//! and the cumulative exception flags IOC/DZC/OFC/UFC/IXC/IDC.
//!
//! Three layers:
//!
//! 1. `softfp_*` proptests: the emulator's soft-float
//!    (`mimop_rp2350::cpu::softfp`) against the independent exact-rational
//!    transcription of the Armv8-M pseudocode in `cpu/cortex-m/tests/support/fp_ref.rs`, over
//!    random operands (biased towards specials, denormals, the
//!    overflow/underflow boundaries and short significands that produce
//!    exact results and ties) and random FPSCR values (every RMode, FZ, DN,
//!    AHP, random pre-set flags). Result bits and the whole FPSCR after the
//!    operation must match.
//! 2. `insn_*`: every FPSCR-affected instruction executed on the full
//!    `Rp2350System` (encodings from `arm-none-eabi-as -mcpu=cortex-m33
//!    -mfpu=fpv5-sp-d16`) against the reference composed per the
//!    instruction's pseudocode (e.g. VNMLA = FPAdd(FPNeg(D), FPNeg(FPMul(N,
//!    M)))), so the wiring (operand order, negations, explicit rounding,
//!    fixed-point sizes, half selection) is pinned too.
//! 3. Hand-computed flag vectors that do not depend on the reference.

#[path = "../../../cpu/cortex-m/tests/support/fp_ref.rs"]
mod fp_ref;

use fp_ref::Rnd;
use mimop_rp2350::cpu::CpuState;
use mimop_rp2350::cpu::softfp::{self, Rounding};
use mimop_rp2350::system::{CpuCore, Rp2350System};
use proptest::prelude::*;

const CODE_BASE: u32 = 0x2000_0000;
const STACK_TOP: u32 = 0x2008_0000;
const CPACR_FULL: u32 = 0x00F0_0000;

const IOC: u32 = 1 << 0;
const DZC: u32 = 1 << 1;
const OFC: u32 = 1 << 2;
const UFC: u32 = 1 << 3;
const IXC: u32 = 1 << 4;
const IDC: u32 = 1 << 7;
const FZ: u32 = 1 << 24;
const DN: u32 = 1 << 25;
const AHP: u32 = 1 << 26;
const RN: u32 = 0 << 22;
const RP: u32 = 1 << 22;
const RM: u32 = 2 << 22;
const RZ: u32 = 3 << 22;

fn f(v: f32) -> u32 {
    v.to_bits()
}

fn to_ref(r: Rounding) -> Rnd {
    match r {
        Rounding::TiesEven => Rnd::TieEven,
        Rounding::PlusInf => Rnd::PosInf,
        Rounding::MinusInf => Rnd::NegInf,
        Rounding::Zero => Rnd::Zero,
        Rounding::TiesAway => Rnd::TieAway,
    }
}

// ---------------------------------------------------------------------------
// Strategies
// ---------------------------------------------------------------------------

const SPECIALS: [u32; 20] = [
    0x0000_0000,
    0x8000_0000,
    0x7F80_0000,
    0xFF80_0000,
    0x7FC0_0000,
    0xFFC0_1234,
    0x7F80_0001, // sNaN
    0xFFA0_0005, // sNaN
    0x7F7F_FFFF, // max
    0xFF7F_FFFF,
    0x0080_0000, // min normal
    0x8080_0000,
    0x0000_0001, // min denormal
    0x807F_FFFF, // max denormal
    0x3F80_0000, // 1.0
    0xBF80_0000,
    0x4000_0000, // 2.0
    0x3F00_0000, // 0.5
    0x3F80_0001,
    0x4B80_0000, // 2^24
];

/// Operand bits: a mix of arbitrary words, specials, values around the
/// denormal / overflow boundaries and short significands (exact results
/// and ties).
fn operand() -> impl Strategy<Value = u32> {
    prop_oneof![
        3 => any::<u32>(),
        2 => proptest::sample::select(&SPECIALS[..]),
        // Exponent near the bottom (denormal / min-normal) or the top.
        3 => (any::<bool>(), prop_oneof![0u32..4, 100u32..155, 250u32..255], any::<u32>())
            .prop_map(|(s, e, fr)| ((s as u32) << 31) | (e << 23) | (fr & 0x7F_FFFF)),
        // Few significant bits: frac keeps only its top k or bottom k bits.
        3 => (any::<bool>(), 0u32..255, 0u32..24, any::<bool>(), any::<u32>())
            .prop_map(|(s, e, k, top, fr)| {
                let mask = if top {
                    (0x7F_FFFFu32 >> k) ^ 0x7F_FFFF
                } else {
                    (1u32 << k) - 1
                };
                ((s as u32) << 31) | (e << 23) | (fr & mask)
            }),
    ]
}

/// A second operand close in exponent to `a` (cancellation, exact sums).
fn pair() -> impl Strategy<Value = (u32, u32)> {
    prop_oneof![
        (operand(), operand()),
        (operand(), -30i32..30, any::<bool>(), any::<u32>(), 0u32..24)
            .prop_map(|(a, de, s, fr, k)| {
                let e = (((a >> 23) & 0xFF) as i32 + de).clamp(0, 255) as u32;
                let frac = if k == 0 {
                    a & 0x7F_FFFF
                } else {
                    fr & ((1u32 << k) - 1)
                };
                ((s as u32) << 31) | (e << 23) | frac
            })
            .prop_flat_map(|b| (operand(), Just(b))),
    ]
}

/// Singles on or next to the half-precision grid (ties, exact values,
/// the denormal and overflow boundaries of binary16).
fn half_grid() -> impl Strategy<Value = u32> {
    (any::<bool>(), 95u32..146, any::<u32>(), 0u32..4).prop_map(|(s, e, fr, low)| {
        let frac = (fr & 0x7F_E000) | ((fr & 1) << 12) | [0, 1, 0x800, 0xFFF][low as usize];
        ((s as u32) << 31) | (e << 23) | (frac & 0x7F_FFFF)
    })
}

/// FPSCR: random RMode / FZ / DN / AHP, NZCV and pre-set flags.
fn fpscr() -> impl Strategy<Value = u32> {
    (
        0u32..4,
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        any::<u32>(),
        0u32..3,
    )
        .prop_map(|(rmode, fz, dn, ahp, rand, flag_mode)| {
            let flags = match flag_mode {
                0 => 0,
                1 => rand & 0x9F,
                _ => IXC,
            };
            (rand & 0xF000_0000)
                | (rmode << 22)
                | ((fz as u32) * FZ)
                | ((dn as u32) * DN)
                | ((ahp as u32) * AHP)
                | flags
        })
}

fn rounding() -> impl Strategy<Value = Rounding> {
    proptest::sample::select(vec![
        Rounding::TiesEven,
        Rounding::PlusInf,
        Rounding::MinusInf,
        Rounding::Zero,
        Rounding::TiesAway,
    ])
}

// ---------------------------------------------------------------------------
// Layer 1: soft-float vs reference
// ---------------------------------------------------------------------------

macro_rules! check2 {
    ($emu:expr, $rf:expr, $fpscr:expr, $a:expr, $b:expr) => {{
        let (mut e1, mut e2) = ($fpscr, $fpscr);
        let got = $emu(&mut e1, $a, $b);
        let want = $rf(&mut e2, $a, $b);
        prop_assert_eq!(
            (got, e1),
            (want, e2),
            "a={:#010X} b={:#010X} fpscr={:#010X}",
            $a,
            $b,
            $fpscr
        );
    }};
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4000))]

    #[test]
    fn softfp_add((a, b) in pair(), fp in fpscr()) {
        check2!(softfp::add, fp_ref::add, fp, a, b);
    }

    #[test]
    fn softfp_sub((a, b) in pair(), fp in fpscr()) {
        check2!(softfp::sub, fp_ref::sub, fp, a, b);
    }

    #[test]
    fn softfp_mul(a in operand(), b in operand(), fp in fpscr()) {
        check2!(softfp::mul, fp_ref::mul, fp, a, b);
    }

    #[test]
    fn softfp_div(a in operand(), b in operand(), fp in fpscr()) {
        check2!(softfp::div, fp_ref::div, fp, a, b);
    }

    #[test]
    fn softfp_sqrt(a in operand(), fp in fpscr()) {
        let (mut e1, mut e2) = (fp, fp);
        let got = softfp::sqrt(&mut e1, a);
        let want = fp_ref::sqrt(&mut e2, a);
        prop_assert_eq!((got, e1), (want, e2), "a={:#010X} fpscr={:#010X}", a, fp);
    }

    #[test]
    fn softfp_mul_add(c in operand(), (a, b) in pair(), fp in fpscr(), cancel in any::<bool>()) {
        // Half the cases pick the addend near -(a*b) so the fused sum
        // cancels massively.
        let c = if cancel {
            let p = f32::from_bits(a) * f32::from_bits(b);
            let t = (-p).to_bits();
            t ^ (c & 0xF)
        } else {
            c
        };
        let (mut e1, mut e2) = (fp, fp);
        let got = softfp::mul_add(&mut e1, c, a, b);
        let want = fp_ref::mul_add(&mut e2, c, a, b);
        prop_assert_eq!(
            (got, e1),
            (want, e2),
            "c={:#010X} a={:#010X} b={:#010X} fpscr={:#010X}", c, a, b, fp
        );
    }

    #[test]
    fn softfp_compare((a, b) in pair(), fp in fpscr(), e in any::<bool>()) {
        let (mut e1, mut e2) = (fp, fp);
        let got = softfp::compare(&mut e1, a, b, e);
        let want = fp_ref::compare(&mut e2, a, b, e);
        prop_assert_eq!((got, e1), (want, e2), "a={:#010X} b={:#010X} fpscr={:#010X}", a, b, fp);
    }

    #[test]
    fn softfp_to_fixed(
        a in operand(),
        fp in fpscr(),
        r in rounding(),
        size in prop_oneof![Just(16u8), Just(32u8)],
        unsigned in any::<bool>(),
        fb in 0u8..=32,
    ) {
        let fbits = fb.min(size);
        let (mut e1, mut e2) = (fp, fp);
        let got = softfp::to_fixed(&mut e1, a, fbits, size, unsigned, r);
        let want = fp_ref::to_fixed(&mut e2, a, fbits as u32, size as u32, unsigned, to_ref(r));
        prop_assert_eq!((got, e1), (want, e2), "a={:#010X} fpscr={:#010X}", a, fp);
    }

    #[test]
    fn softfp_fixed_to_fp(
        a in any::<u32>(),
        fp in fpscr(),
        r in rounding(),
        size in prop_oneof![Just(16u8), Just(32u8)],
        unsigned in any::<bool>(),
        fb in 0u8..=32,
    ) {
        let fbits = fb.min(size);
        let (mut e1, mut e2) = (fp, fp);
        let got = softfp::fixed_to_fp(&mut e1, a, fbits, size, unsigned, r);
        let want = fp_ref::fixed_to_fp(&mut e2, a, fbits as u32, size as u32, unsigned, to_ref(r));
        prop_assert_eq!((got, e1), (want, e2), "a={:#010X} fpscr={:#010X}", a, fp);
    }

    #[test]
    fn softfp_round_int(a in operand(), fp in fpscr(), r in rounding(), exact in any::<bool>()) {
        let (mut e1, mut e2) = (fp, fp);
        let got = softfp::round_int(&mut e1, a, r, exact);
        let want = fp_ref::round_int(&mut e2, a, to_ref(r), exact);
        prop_assert_eq!((got, e1), (want, e2), "a={:#010X} fpscr={:#010X}", a, fp);
    }

    #[test]
    fn softfp_f32_to_f16(a in prop_oneof![operand(), half_grid()], fp in fpscr()) {
        let (mut e1, mut e2) = (fp, fp);
        let got = softfp::f32_to_f16(&mut e1, a);
        let want = fp_ref::f32_to_f16(&mut e2, a);
        prop_assert_eq!((got, e1), (want, e2), "a={:#010X} fpscr={:#010X}", a, fp);
    }

    #[test]
    fn softfp_max_min_num((a, b) in pair(), fp in fpscr(), min in any::<bool>()) {
        let (mut e1, mut e2) = (fp, fp);
        let got = softfp::max_min_num(&mut e1, a, b, min);
        let want = fp_ref::max_min_num(&mut e2, a, b, min);
        prop_assert_eq!((got, e1), (want, e2), "a={:#010X} b={:#010X} fpscr={:#010X}", a, b, fp);
    }
}

#[test]
fn softfp_f16_to_f32_exhaustive() {
    for fp in [0, DN, AHP, DN | AHP, FZ | RZ, RP | IXC] {
        for h in 0..=u16::MAX {
            let (mut e1, mut e2) = (fp, fp);
            let got = softfp::f16_to_f32(&mut e1, h);
            let want = fp_ref::f16_to_f32(&mut e2, h);
            assert_eq!((got, e1), (want, e2), "h={h:#06X} fpscr={fp:#010X}");
        }
    }
}

#[test]
fn softfp_f16_round_trip_in_every_mode() {
    // Every non-NaN half converts to single and back unchanged and exactly
    // (no flags), in every rounding mode and in both half formats.
    for fp in [RN, RP, RM, RZ, RN | AHP, RZ | AHP] {
        for h in 0..=u16::MAX {
            let mut e = fp;
            let w = softfp::f16_to_f32(&mut e, h);
            if w & 0x7FFF_FFFF > 0x7F80_0000 {
                continue;
            }
            let back = softfp::f32_to_f16(&mut e, w);
            assert_eq!((back, e), (h, fp), "h={h:#06X} fpscr={fp:#010X}");
        }
    }
}

// ---------------------------------------------------------------------------
// Layer 2: instruction wiring on the full system
// ---------------------------------------------------------------------------

fn state_mut(sys: &mut Rp2350System) -> &mut CpuState {
    let CpuCore::Arm(state) = &mut sys.core0 else {
        unreachable!("core0 is ARM")
    };
    state
}

fn state(sys: &Rp2350System) -> &CpuState {
    let CpuCore::Arm(state) = &sys.core0 else {
        unreachable!("core0 is ARM")
    };
    state
}

/// Execute one 32-bit instruction with S0 = d, S1 = n, S2 = m and the
/// given FPSCR; return (S0, FPSCR).
fn exec(insn: (u16, u16), fpscr: u32, d: u32, n: u32, m: u32) -> (u32, u32) {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&insn.0.to_le_bytes());
    bytes.extend_from_slice(&insn.1.to_le_bytes());
    bytes.extend_from_slice(&0xE7FEu16.to_le_bytes());
    let mut sys = Rp2350System::new();
    sys.bus.sram_mut().load(CODE_BASE, &bytes);
    sys.scs0.write(0xD88, CPACR_FULL);
    let st = state_mut(&mut sys);
    st.reg.set_pc(CODE_BASE);
    st.reg.set_sp_main(STACK_TOP);
    st.reg.set_lr(0xFFFF_FFFF);
    st.reg.fpscr = fpscr;
    // CONTROL.FPCA = CONTROL.SFPA = 1: the FP context (and so this FPSCR) is already
    // active, so the instruction does not open a new one from FPDSCR.
    st.reg.set_control_bits(0x0c);
    st.reg.s[0] = d;
    st.reg.s[1] = n;
    st.reg.s[2] = m;
    assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
    let st = state(&sys);
    assert_eq!(st.reg.pc(), CODE_BASE + 4, "one instruction retired");
    (st.reg.s[0], st.reg.fpscr)
}

type RefFn = fn(&mut u32, u32, u32, u32) -> u32;

/// (mnemonic, encoding, reference(fpscr, d, n, m) -> new S0).
fn wiring_table() -> Vec<(&'static str, (u16, u16), RefFn)> {
    use fp_ref::*;
    fn rm(fp: &u32) -> Rnd {
        fpscr_rnd(*fp)
    }
    vec![
        ("vadd.f32 s0, s1, s2", (0xEE30, 0x0A81), |fp, _, n, m| {
            add(fp, n, m)
        }),
        ("vsub.f32 s0, s1, s2", (0xEE30, 0x0AC1), |fp, _, n, m| {
            sub(fp, n, m)
        }),
        ("vmul.f32 s0, s1, s2", (0xEE20, 0x0A81), |fp, _, n, m| {
            mul(fp, n, m)
        }),
        ("vdiv.f32 s0, s1, s2", (0xEE80, 0x0A81), |fp, _, n, m| {
            div(fp, n, m)
        }),
        ("vmla.f32 s0, s1, s2", (0xEE00, 0x0A81), |fp, d, n, m| {
            let p = mul(fp, n, m);
            add(fp, d, p)
        }),
        ("vmls.f32 s0, s1, s2", (0xEE00, 0x0AC1), |fp, d, n, m| {
            let p = mul(fp, n, m);
            add(fp, d, neg(p))
        }),
        ("vnmla.f32 s0, s1, s2", (0xEE10, 0x0AC1), |fp, d, n, m| {
            let p = mul(fp, n, m);
            add(fp, neg(d), neg(p))
        }),
        ("vnmls.f32 s0, s1, s2", (0xEE10, 0x0A81), |fp, d, n, m| {
            let p = mul(fp, n, m);
            add(fp, neg(d), p)
        }),
        ("vnmul.f32 s0, s1, s2", (0xEE20, 0x0AC1), |fp, _, n, m| {
            neg(mul(fp, n, m))
        }),
        ("vfma.f32 s0, s1, s2", (0xEEA0, 0x0A81), |fp, d, n, m| {
            mul_add(fp, d, n, m)
        }),
        ("vfms.f32 s0, s1, s2", (0xEEA0, 0x0AC1), |fp, d, n, m| {
            mul_add(fp, d, neg(n), m)
        }),
        ("vfnma.f32 s0, s1, s2", (0xEE90, 0x0AC1), |fp, d, n, m| {
            mul_add(fp, neg(d), neg(n), m)
        }),
        ("vfnms.f32 s0, s1, s2", (0xEE90, 0x0A81), |fp, d, n, m| {
            mul_add(fp, neg(d), n, m)
        }),
        ("vsqrt.f32 s0, s1", (0xEEB1, 0x0AE0), |fp, _, n, _| {
            sqrt(fp, n)
        }),
        ("vabs.f32 s0, s1", (0xEEB0, 0x0AE0), |_, _, n, _| abs(n)),
        ("vneg.f32 s0, s1", (0xEEB1, 0x0A60), |_, _, n, _| neg(n)),
        ("vcmp.f32 s1, s2", (0xEEF4, 0x0A41), |fp, d, n, m| {
            let nzcv = compare(fp, n, m, false);
            *fp = (*fp & 0x0FFF_FFFF) | (nzcv << 28);
            d
        }),
        ("vcmpe.f32 s1, s2", (0xEEF4, 0x0AC1), |fp, d, n, m| {
            let nzcv = compare(fp, n, m, true);
            *fp = (*fp & 0x0FFF_FFFF) | (nzcv << 28);
            d
        }),
        ("vcmp.f32 s1, #0", (0xEEF5, 0x0A40), |fp, d, n, _| {
            let nzcv = compare(fp, n, 0, false);
            *fp = (*fp & 0x0FFF_FFFF) | (nzcv << 28);
            d
        }),
        ("vcmpe.f32 s1, #0", (0xEEF5, 0x0AC0), |fp, d, n, _| {
            let nzcv = compare(fp, n, 0, true);
            *fp = (*fp & 0x0FFF_FFFF) | (nzcv << 28);
            d
        }),
        ("vcvt.s32.f32 s0, s1", (0xEEBD, 0x0AE0), |fp, _, n, _| {
            to_fixed(fp, n, 0, 32, false, Rnd::Zero)
        }),
        ("vcvt.u32.f32 s0, s1", (0xEEBC, 0x0AE0), |fp, _, n, _| {
            to_fixed(fp, n, 0, 32, true, Rnd::Zero)
        }),
        ("vcvtr.s32.f32 s0, s1", (0xEEBD, 0x0A60), |fp, _, n, _| {
            let r = rm(fp);
            to_fixed(fp, n, 0, 32, false, r)
        }),
        ("vcvtr.u32.f32 s0, s1", (0xEEBC, 0x0A60), |fp, _, n, _| {
            let r = rm(fp);
            to_fixed(fp, n, 0, 32, true, r)
        }),
        ("vcvt.f32.s32 s0, s1", (0xEEB8, 0x0AE0), |fp, _, n, _| {
            let r = rm(fp);
            fixed_to_fp(fp, n, 0, 32, false, r)
        }),
        ("vcvt.f32.u32 s0, s1", (0xEEB8, 0x0A60), |fp, _, n, _| {
            let r = rm(fp);
            fixed_to_fp(fp, n, 0, 32, true, r)
        }),
        // Fixed point: float → fixed is RZ, fixed → float is RN, both
        // regardless of FPSCR.RMode (ARM ARM VCVT between floating-point
        // and fixed-point).
        (
            "vcvt.s32.f32 s0, s0, #7",
            (0xEEBE, 0x0AEC),
            |fp, d, _, _| to_fixed(fp, d, 7, 32, false, Rnd::Zero),
        ),
        (
            "vcvt.u16.f32 s0, s0, #3",
            (0xEEBF, 0x0A66),
            |fp, d, _, _| to_fixed(fp, d, 3, 16, true, Rnd::Zero),
        ),
        (
            "vcvt.u32.f32 s0, s0, #32",
            (0xEEBF, 0x0AC0),
            |fp, d, _, _| to_fixed(fp, d, 32, 32, true, Rnd::Zero),
        ),
        (
            "vcvt.f32.s32 s0, s0, #7",
            (0xEEBA, 0x0AEC),
            |fp, d, _, _| fixed_to_fp(fp, d, 7, 32, false, Rnd::TieEven),
        ),
        (
            "vcvt.f32.u16 s0, s0, #3",
            (0xEEBB, 0x0A66),
            |fp, d, _, _| fixed_to_fp(fp, d, 3, 16, true, Rnd::TieEven),
        ),
        (
            "vcvt.f32.s16 s0, s0, #16",
            (0xEEBA, 0x0A40),
            |fp, d, _, _| fixed_to_fp(fp, d, 16, 16, false, Rnd::TieEven),
        ),
        ("vcvtb.f16.f32 s0, s1", (0xEEB3, 0x0A60), |fp, d, n, _| {
            (d & 0xFFFF_0000) | f32_to_f16(fp, n) as u32
        }),
        ("vcvtt.f16.f32 s0, s1", (0xEEB3, 0x0AE0), |fp, d, n, _| {
            (d & 0xFFFF) | ((f32_to_f16(fp, n) as u32) << 16)
        }),
        ("vcvtb.f32.f16 s0, s1", (0xEEB2, 0x0A60), |fp, _, n, _| {
            f16_to_f32(fp, n as u16)
        }),
        ("vcvtt.f32.f16 s0, s1", (0xEEB2, 0x0AE0), |fp, _, n, _| {
            f16_to_f32(fp, (n >> 16) as u16)
        }),
        ("vrintr.f32 s0, s1", (0xEEB6, 0x0A60), |fp, _, n, _| {
            let r = rm(fp);
            round_int(fp, n, r, false)
        }),
        ("vrintz.f32 s0, s1", (0xEEB6, 0x0AE0), |fp, _, n, _| {
            round_int(fp, n, Rnd::Zero, false)
        }),
        ("vrintx.f32 s0, s1", (0xEEB7, 0x0A60), |fp, _, n, _| {
            let r = rm(fp);
            round_int(fp, n, r, true)
        }),
        ("vrinta.f32 s0, s1", (0xFEB8, 0x0A60), |fp, _, n, _| {
            round_int(fp, n, Rnd::TieAway, false)
        }),
        ("vrintn.f32 s0, s1", (0xFEB9, 0x0A60), |fp, _, n, _| {
            round_int(fp, n, Rnd::TieEven, false)
        }),
        ("vrintp.f32 s0, s1", (0xFEBA, 0x0A60), |fp, _, n, _| {
            round_int(fp, n, Rnd::PosInf, false)
        }),
        ("vrintm.f32 s0, s1", (0xFEBB, 0x0A60), |fp, _, n, _| {
            round_int(fp, n, Rnd::NegInf, false)
        }),
        ("vcvta.s32.f32 s0, s1", (0xFEBC, 0x0AE0), |fp, _, n, _| {
            to_fixed(fp, n, 0, 32, false, Rnd::TieAway)
        }),
        ("vcvtn.u32.f32 s0, s1", (0xFEBD, 0x0A60), |fp, _, n, _| {
            to_fixed(fp, n, 0, 32, true, Rnd::TieEven)
        }),
        ("vcvtp.s32.f32 s0, s1", (0xFEBE, 0x0AE0), |fp, _, n, _| {
            to_fixed(fp, n, 0, 32, false, Rnd::PosInf)
        }),
        ("vcvtm.u32.f32 s0, s1", (0xFEBF, 0x0A60), |fp, _, n, _| {
            to_fixed(fp, n, 0, 32, true, Rnd::NegInf)
        }),
        ("vmaxnm.f32 s0, s1, s2", (0xFE80, 0x0A81), |fp, _, n, m| {
            max_min_num(fp, n, m, false)
        }),
        ("vminnm.f32 s0, s1, s2", (0xFE80, 0x0AC1), |fp, _, n, m| {
            max_min_num(fp, n, m, true)
        }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn insn_matches_reference_pseudocode(
        d in operand(),
        (n, m) in pair(),
        fp in fpscr(),
    ) {
        for (name, insn, rf) in wiring_table() {
            let mut want_fp = fp;
            let want = rf(&mut want_fp, d, n, m);
            let got = exec(insn, fp, d, n, m);
            prop_assert_eq!(
                got,
                (want, want_fp),
                "{}: d={:#010X} n={:#010X} m={:#010X} fpscr={:#010X}",
                name, d, n, m, fp
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Layer 3: hand-computed vectors
// ---------------------------------------------------------------------------

const VADD: (u16, u16) = (0xEE30, 0x0A81);
const VSUB: (u16, u16) = (0xEE30, 0x0AC1);
const VMUL: (u16, u16) = (0xEE20, 0x0A81);
const VDIV: (u16, u16) = (0xEE80, 0x0A81);
const VSQRT: (u16, u16) = (0xEEB1, 0x0AE0);
const VCMP: (u16, u16) = (0xEEF4, 0x0A41);
const VCMPE: (u16, u16) = (0xEEF4, 0x0AC1);
const VCVT_S32: (u16, u16) = (0xEEBD, 0x0AE0);
const VCVTR_S32: (u16, u16) = (0xEEBD, 0x0A60);
const VCVT_F32_U32: (u16, u16) = (0xEEB8, 0x0A60);
const VCVTB_F16_F32: (u16, u16) = (0xEEB3, 0x0A60);
const VCVTB_F32_F16: (u16, u16) = (0xEEB2, 0x0A60);
const VRINTR: (u16, u16) = (0xEEB6, 0x0A60);
const VRINTX: (u16, u16) = (0xEEB7, 0x0A60);
const VABS: (u16, u16) = (0xEEB0, 0x0AE0);
const VFMA: (u16, u16) = (0xEEA0, 0x0A81);

/// Run a binary op `S0 = S1 op S2`; return (S0, FPSCR).
fn bin(insn: (u16, u16), fpscr: u32, n: u32, m: u32) -> (u32, u32) {
    exec(insn, fpscr, 0xDEAD_BEEF, n, m)
}

#[test]
fn rounding_modes_on_an_inexact_sum() {
    // 1 + 2^-24 is exactly halfway between 1 and 1 + 2^-23.
    let (one, tiny) = (f(1.0), f(2f32.powi(-24)));
    let up = 0x3F80_0001;
    assert_eq!(bin(VADD, RN, one, tiny), (one, IXC), "RN: tie to even");
    assert_eq!(bin(VADD, RP, one, tiny), (up, RP | IXC), "RP rounds up");
    assert_eq!(bin(VADD, RM, one, tiny), (one, RM | IXC), "RM rounds down");
    assert_eq!(bin(VADD, RZ, one, tiny), (one, RZ | IXC), "RZ truncates");
    // Negative: -1 - 2^-24.
    let (mone, mup) = (f(-1.0), 0xBF80_0001);
    assert_eq!(bin(VSUB, RP, mone, tiny), (mone, RP | IXC));
    assert_eq!(bin(VSUB, RM, mone, tiny), (mup, RM | IXC));
    // 1/3 in every mode.
    let third = f(1.0 / 3.0); // RN: 0x3EAAAAAB (rounded up)
    assert_eq!(bin(VDIV, RN, one, f(3.0)), (third, IXC));
    assert_eq!(bin(VDIV, RZ, one, f(3.0)), (third - 1, RZ | IXC));
    assert_eq!(bin(VDIV, RM, one, f(3.0)), (third - 1, RM | IXC));
    assert_eq!(bin(VDIV, RP, one, f(3.0)), (third, RP | IXC));
    // sqrt(2) = 1.41421356...: between 0x3FB504F3 (1.41421353...) and
    // 0x3FB504F4 (1.41421365...), nearer the lower one.
    assert_eq!(bin(VSQRT, RN, f(2.0), 0), (0x3FB5_04F3, IXC));
    assert_eq!(bin(VSQRT, RZ, f(2.0), 0), (0x3FB5_04F3, RZ | IXC));
    assert_eq!(bin(VSQRT, RP, f(2.0), 0), (0x3FB5_04F4, RP | IXC));
}

#[test]
fn exact_results_raise_no_flag() {
    assert_eq!(bin(VADD, RN, f(1.5), f(2.25)), (f(3.75), 0));
    assert_eq!(bin(VMUL, RZ, f(3.0), f(-0.5)), (f(-1.5), RZ));
    assert_eq!(bin(VDIV, RP, f(1.0), f(4.0)), (f(0.25), RP));
    assert_eq!(bin(VSQRT, RM, f(9.0), 0), (f(3.0), RM));
}

#[test]
fn exact_zero_sum_sign_follows_rounding_mode() {
    let (x, nx) = (f(1.25), f(-1.25));
    assert_eq!(bin(VADD, RN, x, nx), (0, RN));
    assert_eq!(bin(VADD, RP, x, nx), (0, RP));
    assert_eq!(bin(VADD, RZ, x, nx), (0, RZ));
    assert_eq!(bin(VADD, RM, x, nx), (0x8000_0000, RM), "RM: -0");
    assert_eq!(bin(VSUB, RM, x, x), (0x8000_0000, RM));
    // +0 + -0 follows the same rule; -0 + -0 is -0 in every mode.
    assert_eq!(bin(VADD, RN, 0, 0x8000_0000), (0, RN));
    assert_eq!(bin(VADD, RM, 0, 0x8000_0000), (0x8000_0000, RM));
    assert_eq!(bin(VADD, RP, 0x8000_0000, 0x8000_0000), (0x8000_0000, RP));
}

#[test]
fn invalid_divide_by_zero_and_default_nan() {
    // 1/0 → +inf, DZC only.
    assert_eq!(bin(VDIV, 0, f(1.0), 0), (0x7F80_0000, DZC));
    assert_eq!(bin(VDIV, 0, f(-1.0), 0), (0xFF80_0000, DZC));
    // 0/0, inf - inf, 0 * inf, sqrt(-1): default NaN + IOC.
    let inf = 0x7F80_0000;
    assert_eq!(bin(VDIV, 0, 0, 0), (0x7FC0_0000, IOC));
    assert_eq!(bin(VSUB, 0, inf, inf), (0x7FC0_0000, IOC));
    assert_eq!(bin(VMUL, 0, 0x8000_0000, inf), (0x7FC0_0000, IOC));
    assert_eq!(bin(VSQRT, 0, f(-1.0), 0), (0x7FC0_0000, IOC));
    // inf / 0 is inf without DZC (the dividend is not finite).
    assert_eq!(bin(VDIV, 0, inf, 0), (inf, 0));
}

#[test]
fn nan_propagation_signalling_first_and_dn() {
    let (qa, qb, sb) = (0x7FC0_0011, 0xFFC0_0022, 0x7F80_0033);
    // First operand's quiet NaN wins over a later quiet NaN, no flag.
    assert_eq!(bin(VADD, 0, qa, qb), (qa, 0));
    // A signalling NaN wins over an earlier quiet NaN: quieted + IOC.
    assert_eq!(bin(VADD, 0, qa, sb), (0x7FC0_0033, IOC));
    // DN replaces the propagated NaN by the default NaN.
    assert_eq!(bin(VADD, DN, qa, f(1.0)), (0x7FC0_0000, DN));
    assert_eq!(bin(VMUL, DN, sb, f(1.0)), (0x7FC0_0000, DN | IOC));
}

#[test]
fn overflow_and_underflow() {
    let max = 0x7F7F_FFFF;
    // MAX * 2 overflows: inf in RN/RP, MAX in RZ/RM, always OFC|IXC.
    assert_eq!(bin(VMUL, RN, max, f(2.0)), (0x7F80_0000, OFC | IXC));
    assert_eq!(bin(VMUL, RP, max, f(2.0)), (0x7F80_0000, RP | OFC | IXC));
    assert_eq!(bin(VMUL, RZ, max, f(2.0)), (max, RZ | OFC | IXC));
    assert_eq!(bin(VMUL, RM, max, f(2.0)), (max, RM | OFC | IXC));
    assert_eq!(bin(VMUL, RM, max, f(-2.0)), (0xFF80_0000, RM | OFC | IXC));
    // min_normal / 3: tiny and inexact → UFC|IXC, denormal result.
    let min = 0x0080_0000;
    let (r, fl) = bin(VDIV, RN, min, f(3.0));
    assert_eq!((r, fl), (0x002A_AAAB, UFC | IXC));
    // An exact denormal result is tiny but exact: no UFC.
    assert_eq!(bin(VDIV, RN, min, f(2.0)), (0x0040_0000, 0));
    // Tininess is detected before rounding: a result that rounds up to
    // the minimum normal still underflows. (1 - 2^-24) * 2^-126 =
    // min_normal * (1 - 2^-24): computed as (1 - 2^-24) * min_normal.
    let below_one = 0x3F7F_FFFF; // 1 - 2^-24
    assert_eq!(bin(VMUL, RN, below_one, min), (min, UFC | IXC));
}

#[test]
fn flush_to_zero_inputs_and_outputs() {
    let den = 0x0000_1234;
    // Denormal input is flushed (IDC): den + 1.0 = 1.0 exactly, no IXC.
    assert_eq!(bin(VADD, FZ, den, f(1.0)), (f(1.0), FZ | IDC));
    // Without FZ the sum is inexact instead.
    assert_eq!(bin(VADD, 0, den, f(1.0)), (f(1.0), IXC));
    // Signed zero from a flushed negative denormal.
    assert_eq!(bin(VMUL, FZ, 0x8000_0001, f(3.0)), (0x8000_0000, FZ | IDC));
    // Output flush: min_normal / 2 is tiny → +0 and UFC (no IXC), even
    // though the exact result is a representable denormal.
    assert_eq!(bin(VDIV, FZ, 0x0080_0000, f(2.0)), (0, FZ | UFC));
    assert_eq!(bin(VDIV, FZ, 0x8080_0000, f(2.0)), (0x8000_0000, FZ | UFC));
    // Flush uses the unrounded exponent: rounds-to-min-normal still flushes.
    assert_eq!(bin(VMUL, FZ, 0x3F7F_FFFF, 0x0080_0000), (0, FZ | UFC));
    // Comparison of a flushed denormal with zero is equal.
    let (_, fl) = exec(VCMP, FZ, 0, 0x0000_0001, 0);
    assert_eq!(fl, FZ | IDC | (0b0110 << 28));
    // VABS is a bit operation: no flush, no IDC.
    assert_eq!(exec(VABS, FZ, 0, 0x8000_0001, 0), (0x0000_0001, FZ));
}

#[test]
fn compare_flags() {
    let q = 0x7FC0_0000;
    let s = 0x7F80_0001;
    // VCMP: quiet NaN is silent, signalling NaN raises IOC.
    assert_eq!(exec(VCMP, 0, 7, q, f(1.0)), (7, 0b0011 << 28));
    assert_eq!(exec(VCMP, 0, 7, f(1.0), s), (7, (0b0011 << 28) | IOC));
    // VCMPE raises IOC on any NaN.
    assert_eq!(exec(VCMPE, 0, 7, q, f(1.0)), (7, (0b0011 << 28) | IOC));
    // Ordered compares raise nothing.
    assert_eq!(exec(VCMPE, 0, 7, f(1.0), f(2.0)), (7, 0b1000 << 28));
}

#[test]
fn conversions_to_integer() {
    // RTZ VCVT ignores RMode; inexact → IXC.
    assert_eq!(bin(VCVT_S32, RP, f(2.5), 0), (2, RP | IXC));
    // VCVTR follows RMode.
    assert_eq!(bin(VCVTR_S32, RP, f(2.5), 0), (3, RP | IXC));
    assert_eq!(bin(VCVTR_S32, RM, f(-2.5), 0), ((-3i32) as u32, RM | IXC));
    assert_eq!(bin(VCVTR_S32, RN, f(2.5), 0), (2, IXC));
    assert_eq!(bin(VCVTR_S32, RN, f(7.0), 0), (7, 0));
    // Overflow saturates with IOC and no IXC; NaN → 0 with IOC.
    assert_eq!(bin(VCVT_S32, 0, f(3e9), 0), (0x7FFF_FFFF, IOC));
    assert_eq!(bin(VCVT_S32, 0, f(-2.5e9), 0), (0x8000_0000, IOC));
    assert_eq!(bin(VCVT_S32, 0, 0x7FC0_0000, 0), (0, IOC));
    // A negative fraction to unsigned: RTZ gives 0 with IXC only
    // (-0.5 truncates to 0, which is in range).
    let vcvt_u32 = (0xEEBC, 0x0AE0);
    assert_eq!(bin(vcvt_u32, 0, f(-0.5), 0), (0, IXC));
    assert_eq!(bin(vcvt_u32, 0, f(-1.0), 0), (0, IOC));
}

#[test]
fn conversions_from_integer_follow_rmode() {
    // 2^24 + 1 is not representable: RN ties to even (2^24), RP rounds up.
    let v = (1u32 << 24) + 1;
    assert_eq!(bin(VCVT_F32_U32, RN, v, 0), (f(16_777_216.0), IXC));
    assert_eq!(bin(VCVT_F32_U32, RP, v, 0), (f(16_777_218.0), RP | IXC));
    assert_eq!(bin(VCVT_F32_U32, RZ, v, 0), (f(16_777_216.0), RZ | IXC));
    assert_eq!(bin(VCVT_F32_U32, RN, 12345, 0), (f(12345.0), 0));
}

#[test]
fn vrintx_signals_inexact_and_vrintr_does_not() {
    assert_eq!(bin(VRINTR, RP, f(1.25), 0), (f(2.0), RP));
    assert_eq!(bin(VRINTX, RP, f(1.25), 0), (f(2.0), RP | IXC));
    assert_eq!(bin(VRINTX, RM, f(-1.25), 0), (f(-2.0), RM | IXC));
    assert_eq!(bin(VRINTX, RZ, f(-0.75), 0), (0x8000_0000, RZ | IXC));
    assert_eq!(bin(VRINTX, RN, f(3.0), 0), (f(3.0), RN));
}

#[test]
fn half_precision_rounding_dn_and_ahp() {
    let run = |fp: u32, x: u32| {
        let (r, fl) = exec(VCVTB_F16_F32, fp, 0xAAAA_0000, x, 0);
        assert_eq!(r >> 16, 0xAAAA, "top half kept");
        ((r & 0xFFFF) as u16, fl)
    };
    // 1 + 2^-11 is a tie between 1.0 and the next half: RP rounds up.
    let tie = f(1.0 + 2f32.powi(-11));
    assert_eq!(run(RN, tie), (0x3C00, IXC));
    assert_eq!(run(RP, tie), (0x3C01, RP | IXC));
    // 65520 rounds up to 2^16 and overflows IEEE half in RN (inf,
    // OFC|IXC); RZ truncates to the max finite 65504 without overflowing,
    // and 2^16 itself overflows in RZ to the max finite.
    assert_eq!(run(RN, f(65520.0)), (0x7C00, OFC | IXC));
    assert_eq!(run(RZ, f(65520.0)), (0x7BFF, RZ | IXC));
    assert_eq!(run(RZ, f(65536.0)), (0x7BFF, RZ | OFC | IXC));
    // Tiny half result: UFC|IXC (FZ does not apply to halves).
    assert_eq!(run(FZ, f(2f32.powi(-25) * 1.5)), (0x0001, FZ | UFC | IXC));
    // NaN: DN gives the default half NaN; sNaN raises IOC.
    assert_eq!(run(0, 0xFFC0_2000), (0xFE01, 0));
    assert_eq!(run(DN, 0xFFC0_2000), (0x7E00, DN));
    assert_eq!(run(0, 0x7F80_0001), (0x7E00, IOC));
    // AHP: 65520 fits (exponent 31 is normal); NaN → 0 + IOC; inf and
    // overflow saturate to the largest magnitude + IOC (no OFC/IXC).
    assert_eq!(run(AHP, f(65536.0)), (0x7C00, AHP));
    assert_eq!(run(AHP, f(131008.0)), (0x7FFF, AHP));
    assert_eq!(run(AHP, 0xFFC0_0000), (0x8000, AHP | IOC));
    assert_eq!(run(AHP, 0xFF80_0000), (0xFFFF, AHP | IOC));
    assert_eq!(run(AHP, f(1e6)), (0x7FFF, AHP | IOC));
    // Half → single under AHP: 0x7C00 is 65536, 0x7FFF is 131008.
    let back = |fp: u32, h: u32| exec(VCVTB_F32_F16, fp, 0, h, 0);
    assert_eq!(back(AHP, 0x7C00), (f(65536.0), AHP));
    assert_eq!(back(AHP, 0xFFFF), (f(-131008.0), AHP));
    assert_eq!(back(0, 0x7C01), (0x7FC0_2000, IOC));
    assert_eq!(back(DN, 0x7E00), (0x7FC0_0000, DN));
}

#[test]
fn flags_are_cumulative_and_controls_persist() {
    // A flag set earlier stays set; an exact op does not clear it.
    assert_eq!(bin(VADD, UFC | RP, f(1.0), f(1.0)), (f(2.0), UFC | RP));
    // NZCV is untouched by arithmetic.
    let nzcv = 0xA000_0000;
    assert_eq!(bin(VDIV, nzcv, f(1.0), 0), (0x7F80_0000, nzcv | DZC));
}

#[test]
fn fused_multiply_add_single_rounding_in_directed_modes() {
    // (1 + 2^-23)^2 - 1 = 2^-22 * (1 + 2^-24): one bit too many, so RZ
    // truncates to 2^-22 and RP rounds up to 2^-22 * (1 + 2^-23).
    let a = 0x3F80_0001;
    assert_eq!(exec(VFMA, RZ, f(-1.0), a, a), (f(2f32.powi(-22)), RZ | IXC));
    assert_eq!(exec(VFMA, RP, f(-1.0), a, a), (0x3480_0001, RP | IXC));
    // (1 + 2^-23) * (1 - 2^-23) - 1 = -2^-46 exactly.
    assert_eq!(
        exec(VFMA, RM, f(-1.0), a, 0x3F7F_FFFE),
        (f(-(2f32.powi(-46))), RM)
    );
    // 1 + 2^-30 * 2^-30: RP rounds to the next float above 1.
    let t = f(2f32.powi(-30));
    assert_eq!(exec(VFMA, RP, f(1.0), t, t), (0x3F80_0001, RP | IXC));
    assert_eq!(exec(VFMA, RN, f(1.0), t, t), (f(1.0), IXC));
    // VFMA with inf * 0 and a quiet NaN addend: default NaN + IOC.
    assert_eq!(
        exec(VFMA, 0, 0x7FC0_0123, 0x7F80_0000, 0),
        (0x7FC0_0000, IOC)
    );
}
