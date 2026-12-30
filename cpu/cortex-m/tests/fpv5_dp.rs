//! Thumb halfwords from arm-none-eabi-as -mthumb -mcpu=cortex-m7 -mfpu=fpv5-d16
//! (.syntax unified, .thumb) and arm-none-eabi-objdump -d. Arithmetic uses
//! d0,d1,d2, unary operations d0,d2 and mixed conversions s31 and d0 or d2.
#[path = "support/fp_ref.rs"]
mod fp_ref;
#[path = "support/profile_bus.rs"]
mod profile_bus;
use fp_ref::*;
use mimop_cortex_m::mainline::{
    CortexM7, decode_cache::DecodeCache, execute::CpuError, state::CpuState,
};
use profile_bus::{BASE, step, with_bus};

type State = CpuState<CortexM7>;
const FULL: u32 = 0xf00000;
const SIGN: u64 = 1 << 63;
const NAN: u64 = 0xfff8_1234_5678_aaaa;
fn put(s: &mut State, d: usize, v: u64) {
    s.s[2 * d] = v as u32;
    s.s[2 * d + 1] = (v >> 32) as u32;
}
fn get(s: &State, d: usize) -> u64 {
    s.s[2 * d] as u64 | ((s.s[2 * d + 1] as u64) << 32)
}

fn run(word: u32, fpscr: u32, d: u64, n: u64, m: u64, s31: u32) -> State {
    let (mut s, mut bus) = with_bus::<CortexM7>(&[(word >> 16) as u16, word as u16], FULL);
    s.set_control(4);
    s.fpscr = fpscr;
    put(&mut s, 0, d);
    put(&mut s, 1, n);
    put(&mut s, 2, m);
    s.s[31] = s31;
    mimop_cortex_m::mainline::execute::execute_one(&mut s, &mut bus, &()).unwrap();
    assert_eq!(s.pc(), BASE + 4);
    s
}

#[test]
fn arithmetic_and_accumulation() {
    for rm in ALL_RMODES {
        for (controls, d, n, m) in [
            (
                0,
                (-1.0f64).to_bits(),
                1.0000000000000002f64.to_bits(),
                0.9999999999999998f64.to_bits(),
            ),
            (0, 2f64.to_bits(), 1f64.to_bits(), 3f64.to_bits()),
            (0, NAN, NAN + 1, NAN + 2),
            (DN, 0, NAN, 0x7ff0_0000_0000_0001),
            (FZ, 1, 1, 1f64.to_bits()),
            (0, 0, 1f64.to_bits(), 0),
        ] {
            let f = controls | (rm << 22);
            for word in [
                0xee01_0b02,
                0xee01_0b42,
                0xee11_0b42,
                0xee11_0b02,
                0xee21_0b42,
                0xee21_0b02,
                0xee31_0b02,
                0xee31_0b42,
                0xee81_0b02,
                0xeea1_0b02,
                0xeea1_0b42,
                0xee91_0b42,
                0xee91_0b02,
                0xfe81_0b02,
                0xfe81_0b42,
                0xeeb1_0bc2,
            ] {
                let mut flags = f;
                let r = &mut flags;
                let expected = match word {
                    0xee01_0b02 | 0xee01_0b42 | 0xee11_0b42 | 0xee11_0b02 => {
                        let p = mul_64(r, n, m);
                        match word {
                            0xee01_0b02 => add_64(r, d, p),
                            0xee01_0b42 => add_64(r, d, p ^ SIGN),
                            0xee11_0b42 => add_64(r, d ^ SIGN, p ^ SIGN),
                            _ => add_64(r, d ^ SIGN, p),
                        }
                    }
                    0xee21_0b42 => mul_64(r, n, m) ^ SIGN,
                    0xee21_0b02 => mul_64(r, n, m),
                    0xee31_0b02 => add_64(r, n, m),
                    0xee31_0b42 => sub_64(r, n, m),
                    0xee81_0b02 => div_64(r, n, m),
                    0xeea1_0b02 => mul_add_64(r, d, n, m),
                    0xeea1_0b42 => mul_add_64(r, d, n ^ SIGN, m),
                    0xee91_0b42 => mul_add_64(r, d ^ SIGN, n ^ SIGN, m),
                    0xee91_0b02 => mul_add_64(r, d ^ SIGN, n, m),
                    0xfe81_0b02 => max_min_num_64(r, n, m, false),
                    0xfe81_0b42 => max_min_num_64(r, n, m, true),
                    0xeeb1_0bc2 => sqrt_64(r, m),
                    _ => unreachable!(),
                };
                let s = run(word, f, d, n, m, 0);
                assert_eq!((get(&s, 0), s.fpscr), (expected, flags), "{word:x} {f:x}");
            }
        }
    }
}

#[test]
fn moves_sign_and_select() {
    assert_eq!(
        get(&run(0xeebf_fb08, 0, 0, 0, 0, 0), 15),
        (-1.5f64).to_bits()
    );
    for (word, v) in [
        (0xeeb0_0b42, NAN),
        (0xeeb0_0bc2, NAN & !SIGN),
        (0xeeb1_0b42, NAN ^ SIGN),
    ] {
        let s = run(word, DN, 0, 0, NAN, 0);
        assert_eq!((get(&s, 0), s.fpscr), (v, DN));
    }
    for (hw, cond) in [(0xfe01, 0), (0xfe11, 1), (0xfe21, 2), (0xfe31, 3)] {
        for flags in 0..16 {
            let (mut s, mut bus) = with_bus::<CortexM7>(&[hw, 0x0b02], FULL);
            s.restore_xpsr((flags << 28) | (1 << 24));
            put(&mut s, 1, NAN);
            put(&mut s, 2, 1);
            let ge = (flags & 8 != 0) == (flags & 1 != 0);
            let yes = [flags & 4 != 0, flags & 1 != 0, ge, ge && flags & 4 == 0][cond];
            step(&mut s, &mut bus, true, &mut DecodeCache::new()).unwrap();
            assert_eq!(get(&s, 0), if yes { NAN } else { 1 });
        }
    }
}

#[test]
fn compare_and_vmrs() {
    for (hw, zero) in [(0xeeb4, false), (0xeeb5, true)] {
        for signal in [false, true] {
            for d in [0, NAN, 1f64.to_bits(), (-1f64).to_bits()] {
                let m = 2f64.to_bits();
                let mut f = IXC;
                let nzcv = compare_64(&mut f, d, if zero { 0 } else { m }, signal);
                let (mut s, mut bus) = with_bus::<CortexM7>(
                    &[
                        hw,
                        0xb40 | if zero { 0 } else { 2 } | if signal { 128 } else { 0 },
                        0xeef1,
                        0xfa10,
                    ],
                    FULL,
                );
                s.fpscr = IXC | 0xf0000000;
                put(&mut s, 0, d);
                put(&mut s, 2, m);
                let mut cache = DecodeCache::new();
                step(&mut s, &mut bus, true, &mut cache).unwrap();
                assert_eq!(s.fpscr, f | (nzcv << 28));
                step(&mut s, &mut bus, true, &mut cache).unwrap();
                assert_eq!(s.xpsr() >> 28, nzcv);
            }
        }
    }
}

#[test]
fn rounding_and_integer_conversions() {
    use Rnd::*;
    for mode in ALL_RMODES {
        let f = mode << 22;
        let current = fpscr_rnd(f);
        for m in [2.5f64.to_bits(), (-2.5f64).to_bits(), NAN] {
            for (word, rnd, exact) in [
                (0xeeb6_0b42, current, false),
                (0xeeb6_0bc2, Zero, false),
                (0xeeb7_0b42, current, true),
                (0xfeb8_0b42, TieAway, false),
                (0xfeb9_0b42, TieEven, false),
                (0xfeba_0b42, PosInf, false),
                (0xfebb_0b42, NegInf, false),
            ] {
                let mut flags = f;
                let expected = round_int_64(&mut flags, m, rnd, exact);
                let s = run(word, f, 0, 0, m, 0);
                assert_eq!((get(&s, 0), s.fpscr), (expected, flags));
            }
            for (signed, unsigned, rnd) in [
                (0xeefd_fbc2, 0xeefc_fbc2, Zero),
                (0xeefd_fb42, 0xeefc_fb42, current),
                (0xfefc_fbc2, 0xfefc_fb42, TieAway),
                (0xfefd_fbc2, 0xfefd_fb42, TieEven),
                (0xfefe_fbc2, 0xfefe_fb42, PosInf),
                (0xfeff_fbc2, 0xfeff_fb42, NegInf),
            ] {
                for (word, u) in [(signed, false), (unsigned, true)] {
                    let mut flags = f;
                    let expected = to_fixed_64(&mut flags, m, 0, 32, u, rnd);
                    let s = run(word, f, 0, 0, m, 0);
                    assert_eq!((s.s[31], s.fpscr), (expected, flags));
                }
            }
        }
        for (word, u) in [(0xeeb8_0bef, false), (0xeeb8_0b6f, true)] {
            let mut flags = f;
            let expected = fixed_to_fp_64(&mut flags, 0xfffffffe, 0, 32, u, current);
            let s = run(word, f, 0, 0, 0, 0xfffffffe);
            assert_eq!((get(&s, 0), s.fpscr), (expected, flags));
        }
    }
}

#[test]
fn fixed_point_in_place() {
    for (from, to, size, u) in [
        (0xeeba_0b64, 0xeebe_0b64, 16, false),
        (0xeebb_0b64, 0xeebf_0b64, 16, true),
        (0xeeba_0bec, 0xeebe_0bec, 32, false),
        (0xeebb_0bec, 0xeebf_0bec, 32, true),
    ] {
        let f = 1 << 22;
        let mut flags = f;
        let v = if u { 2.501f64 } else { -2.501f64 }.to_bits();
        let bits = to_fixed_64(&mut flags, v, 7, size, u, Rnd::Zero);
        let expected = if u { bits as u64 } else { bits as i32 as u64 };
        let s = run(to, f, v, 0, 0, 0);
        assert_eq!((get(&s, 0), s.fpscr), (expected, flags));
        let v = fixed_to_fp_64(&mut flags, bits, 7, size, u, Rnd::TieEven);
        let s = run(from, s.fpscr, expected, 0, 0, 0);
        assert_eq!((get(&s, 0), s.fpscr), (v, flags));
    }
}

#[test]
fn precision_conversions() {
    for f in [0, AHP, DN, FZ] {
        for (m, x) in [
            (NAN, 0x7fa1_fc11),
            (1, 1),
            (1.0001f64.to_bits(), 0x3f80_4000),
        ] {
            let mut flags = f;
            let v = f32_to_f64(&mut flags, x);
            let s = run(0xeeb7_0aef, f, 0, 0, 0, x);
            assert_eq!((get(&s, 0), s.fpscr), (v, flags));
            let mut flags = f;
            let v = f64_to_f32(&mut flags, m);
            let s = run(0xeef7_fbc2, f, 0, 0, m, 0);
            assert_eq!((s.s[31], s.fpscr), (v, flags));
            for (from, to, shift) in [
                (0xeeb2_0b6f, 0xeef3_fb42, 0),
                (0xeeb2_0bef, 0xeef3_fbc2, 16),
            ] {
                let mut flags = f;
                let v = f16_to_f64(&mut flags, (x >> shift) as u16);
                let s = run(from, f, 0, 0, 0, x);
                assert_eq!((get(&s, 0), s.fpscr), (v, flags));
                let mut flags = f;
                let v = f64_to_f16(&mut flags, m) as u32;
                let s = run(to, f, 0, 0, m, x);
                assert_eq!(
                    (s.s[31], s.fpscr),
                    ((x & !(0xffff << shift)) | (v << shift), flags)
                );
            }
        }
    }
}

#[test]
fn shared_transfers_and_stack() {
    for cached in [false, true] {
        let (mut s, mut bus) = with_bus::<CortexM7>(
            &[
                0xec41, 0x0b18, 0xed84, 0x8b00, 0xed94, 0xfb00, 0xee38, 0x8b0f, 0xed2d, 0x8b10,
                0xecbd, 0x8b10, 0xec53, 0x2b18,
            ],
            FULL,
        );
        let mut cache = DecodeCache::new();
        let x = 0x3ff0_1234_5678_9abc;
        let sum = add_64(&mut 0, x, x);
        s.r[0] = x as u32;
        s.r[1] = (x >> 32) as u32;
        s.r[4] = BASE + 256;
        s.set_sp(BASE + 4096);
        for i in 9..15 {
            put(&mut s, i, i as u64);
        }
        for _ in 0..5 {
            step(&mut s, &mut bus, cached, &mut cache).unwrap();
        }
        assert_eq!(s.sp(), BASE + 4096 - 64);
        assert_eq!(get(&s, 8), sum);
        assert_eq!(get(&s, 15), x);
        let saved = s.s;
        s.s.fill(0);
        for _ in 0..2 {
            step(&mut s, &mut bus, cached, &mut cache).unwrap();
        }
        assert_eq!(s.s, saved);
        assert_eq!(s.sp(), BASE + 4096);
        assert_eq!((s.r[2], s.r[3]), (sum as u32, (sum >> 32) as u32));
    }
}

#[test]
fn access_it_and_context_creation() {
    for cached in [false, true] {
        let mut cache = DecodeCache::new();
        let (mut s, mut bus) = with_bus::<CortexM7>(&[0xee31, 0xb02], 0);
        assert_eq!(
            step(&mut s, &mut bus, cached, &mut cache),
            Err(CpuError::NoCoprocessor)
        );
        assert_eq!(s.pc(), BASE);
        let (mut s, mut bus) = with_bus::<CortexM7>(&[0xbf08, 0xee31, 0xb02], 0);
        let mut cache = DecodeCache::new();
        bus.fpccr = 1 << 31;
        s.apsr.z = false;
        s.fpscr = IXC;
        put(&mut s, 0, NAN);
        let before = s.s;
        for _ in 0..2 {
            step(&mut s, &mut bus, cached, &mut cache).unwrap();
        }
        assert_eq!(s.pc(), BASE + 6);
        assert_eq!(s.s, before);
        assert_eq!((s.fpscr, s.control()), (IXC, 0));
        for hw in [0xb02, 0xa02] {
            let (mut s, mut bus) = with_bus::<CortexM7>(&[0xee31, hw], FULL);
            let mut cache = DecodeCache::new();
            bus.fpccr = 1 << 31;
            bus.fpdscr = DN | FZ | (1 << 22) | IOC;
            for _ in 0..2 {
                s.set_pc(BASE);
                s.set_control(0);
                s.fpscr = IXC;
                step(&mut s, &mut bus, cached, &mut cache).unwrap();
                assert_eq!((s.control(), s.fpscr), (4, DN | FZ | (1 << 22)));
            }
        }
    }
}

#[test]
fn lazy_save_precedes_overlapping_writes() {
    for cached in [false, true] {
        let (mut s, mut bus) =
            with_bus::<CortexM7>(&[0xeeb0, 0x0b00, 0xeeb7, 0x0ae0, 0xeef7, 0x0bc0], FULL);
        let mut cache = DecodeCache::new();
        bus.fpccr = (1 << 31) | 1;
        bus.fpcar = BASE + 256;
        s.fpscr = DN | IXC;
        for (value, reg) in (1..).zip(&mut s.s[..16]) {
            *reg = value;
        }
        step(&mut s, &mut bus, cached, &mut cache).unwrap();
        for i in 0..16 {
            assert_eq!(bus.ram.peek_u32(bus.fpcar + 4 * i), i + 1);
        }
        assert_eq!(bus.ram.peek_u32(bus.fpcar + 64), DN | IXC);
        assert_eq!(bus.fpccr, 1 << 31);
        assert_eq!(get(&s, 0), 2f64.to_bits());
        // S1 aliases the high word of D0 in both conversions.
        s.s[1] = 3.5f32.to_bits();
        step(&mut s, &mut bus, cached, &mut cache).unwrap();
        assert_eq!(get(&s, 0), 3.5f64.to_bits());
        step(&mut s, &mut bus, cached, &mut cache).unwrap();
        assert_eq!(s.s[1], 3.5f32.to_bits());
    }
}

#[test]
fn fp64_execution_fixture() {
    use std::collections::BTreeMap;
    #[derive(serde::Deserialize)]
    struct Corpus {
        test: Vec<Case>,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Case {
        name: String,
        halfwords: [u16; 2],
        fpscr: u32,
        initial: BTreeMap<String, String>,
        expected: BTreeMap<String, String>,
        expected_fpscr: u32,
    }

    fn apply(s: &mut State, registers: &BTreeMap<String, String>) {
        for (reg, hex) in registers {
            let index = reg[1..].parse::<usize>().unwrap();
            let value = u64::from_str_radix(hex.strip_prefix("0x").unwrap(), 16).unwrap();
            match &reg[..1] {
                "d" => put(s, index, value),
                "s" => s.s[index] = value.try_into().unwrap(),
                _ => panic!("unknown register {reg}"),
            }
        }
    }

    let corpus: Corpus = toml::from_str(include_str!("fixtures/cpu_fp64/edges.toml")).unwrap();
    for case in corpus.test {
        let (mut s, mut bus) = with_bus::<CortexM7>(&case.halfwords, FULL);
        s.set_control(4);
        s.fpscr = case.fpscr;
        apply(&mut s, &case.initial);
        let mut expected = s.clone();
        apply(&mut expected, &case.expected);
        mimop_cortex_m::mainline::execute::execute_one(&mut s, &mut bus, &()).unwrap();
        assert_eq!(s.pc(), BASE + 4, "{}", case.name);
        assert_eq!(s.s, expected.s, "{}", case.name);
        assert_eq!(s.fpscr, case.expected_fpscr, "{}", case.name);
    }
}
