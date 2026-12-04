mod support;
use essiun_hazard3::{DecodeCache, Hart, Hazard3Config, StepOutcome};
use proptest::prelude::*;
use support::Ram;

fn edge() -> impl Strategy<Value = u32> {
    prop_oneof![
        4 => prop::sample::select(vec![0, 1, u32::MAX, i32::MIN as u32, i32::MAX as u32, 0x8000_0001]),
        1 => any::<u32>()
    ]
}
fn execute(word: u32, a: u32, b: u32) -> u32 {
    let mut h = Hart::new(Hazard3Config::default());
    let mut bus = Ram::new();
    bus.load(0, &word.to_le_bytes());
    h.set_reg(10, a);
    h.set_reg(11, b);
    assert_eq!(
        h.step(&mut bus, &(), &mut DecodeCache::new()),
        StepOutcome::Retired
    );
    h.reg(12)
}
fn op(f: u32, sub: u32) -> u32 {
    (sub << 25) | (11 << 20) | (10 << 15) | (f << 12) | (12 << 7) | 0x33
}
fn imm(f: u32, i: u32) -> u32 {
    ((i & 0xfff) << 20) | (10 << 15) | (f << 12) | (12 << 7) | 0x13
}
fn reference(f: u32, sub: u32, a: u32, b: u32) -> u32 {
    if sub == 1 {
        return match f {
            0 => ((a as u64 * b as u64) & 0xffff_ffff) as u32,
            1 => (((a as i32 as i128) * (b as i32 as i128)) >> 32) as u32,
            2 => (((a as i32 as i128) * (b as i128)) >> 32) as u32,
            3 => (((a as u64 * b as u64) >> 32) & 0xffff_ffff) as u32,
            4 => {
                if b == 0 {
                    u32::MAX
                } else if a == 0x8000_0000 && b == u32::MAX {
                    a
                } else {
                    ((a as i32 as i64) / (b as i32 as i64)) as u32
                }
            }
            5 => {
                if b == 0 {
                    u32::MAX
                } else {
                    a / b
                }
            }
            6 => {
                if b == 0 {
                    a
                } else if a == 0x8000_0000 && b == u32::MAX {
                    0
                } else {
                    ((a as i32 as i64) % (b as i32 as i64)) as u32
                }
            }
            _ => {
                if b == 0 {
                    a
                } else {
                    a % b
                }
            }
        };
    }
    match (f, sub) {
        (0, 0) => a.wrapping_add(b),
        (0, 0x20) => a.wrapping_sub(b),
        (1, _) => a.wrapping_shl(b & 31),
        (2, _) => u32::from((a as i32) < (b as i32)),
        (3, _) => u32::from(a < b),
        (4, _) => a ^ b,
        (5, 0) => a >> (b & 31),
        (5, 0x20) => ((a as i32) >> (b & 31)) as u32,
        (6, _) => a | b,
        (7, _) => a & b,
        _ => unreachable!(),
    }
}
proptest! {
    #[test]
    fn register_alu_matches_reference(a in edge(), b in edge()) {
        for (f, sub) in [(0,0),(0,0x20),(1,0),(2,0),(3,0),(4,0),(5,0),(5,0x20),(6,0),(7,0),
                         (0,1),(1,1),(2,1),(3,1),(4,1),(5,1),(6,1),(7,1)] {
            prop_assert_eq!(execute(op(f, sub), a, b), reference(f, sub, a, b), "f={} sub={} a={:#x} b={:#x}", f, sub, a, b);
        }
    }
    #[test]
    fn immediate_alu_matches_reference(a in edge(), i in 0u32..4096) {
        let signed = (((i << 20) as i32) >> 20) as u32;
        for (f, expected) in [
            (0, a.wrapping_add(signed)), (2, u32::from((a as i32) < (signed as i32))),
            (3, u32::from(a < signed)), (4, a ^ signed), (6, a | signed), (7, a & signed)
        ] { prop_assert_eq!(execute(imm(f,i), a, 0), expected, "f={} a={:#x} i={:#x}", f, a, i); }
        let sh = i & 31;
        for (f, encoded, expected) in [
            (1, sh, a << sh), (5, sh, a >> sh), (5, 0x400 | sh, ((a as i32) >> sh) as u32)
        ] { prop_assert_eq!(execute(imm(f,encoded), a, 0), expected); }
    }
}
