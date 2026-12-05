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

proptest! {
    #[test]
    fn bitmanip_matches_simple_reference(a in edge(), b in edge()) {
        let sh = b & 31;
        let count = |trailing: bool| (0..32).take_while(|&i| a & (1 << if trailing { i } else { 31-i }) == 0).count() as u32;
        let pop = (0..32).filter(|&i| a & (1 << i) != 0).count() as u32;
        let revbyte = (0..4).fold(0u32, |v,j| (0..8).fold(v, |x,i| x | (((a >> (j*8+i)) & 1) << (j*8+7-i))));
        let zip = (0..16).fold(0u32, |v,i| v | (((a>>i)&1) << (2*i)) | (((a>>(i+16))&1) << (2*i+1)));
        let unzip = (0..16).fold(0u32, |v,i| v | (((a>>(2*i))&1) << i) | (((a>>(2*i+1))&1) << (i+16)));
        for (f,sub,expected) in [
            (2,0x10,(a<<1).wrapping_add(b)),(4,0x10,(a<<2).wrapping_add(b)),
            (6,0x10,(a<<3).wrapping_add(b)),(7,0x20,a & !b),
            (6,0x20,a | !b),(4,0x20,!(a^b)),
            (4,0x05,if (a as i32)<(b as i32){a}else{b}),
            (6,0x05,if (a as i32)>(b as i32){a}else{b}),
            (5,0x05,a.min(b)),(7,0x05,a.max(b)),
            (1,0x30,a.rotate_left(sh)),(5,0x30,a.rotate_right(sh)),
            (1,0x24,a & !(1<<sh)),(5,0x24,(a>>sh)&1),
            (1,0x34,a ^ (1<<sh)),(1,0x14,a | (1<<sh)),
            (4,0x04,(a&0xffff)|(b<<16)),(7,0x04,(a&255)|((b&255)<<8)),
        ] { prop_assert_eq!(execute(op(f,sub),a,b),expected, "f={} sub={}", f, sub); }
        for (f,i,expected) in [
            (1,0x600,count(false)),(1,0x601,count(true)),(1,0x602,pop),
            (1,0x604,a as i8 as i32 as u32),(1,0x605,a as i16 as i32 as u32),
            (5,0x687,revbyte),(1,0x08f,zip),(5,0x08f,unzip),
            (5,0x698,a.swap_bytes()),(5,0x287,(0..4).fold(0u32, |v,j| v | if (a>>(j*8))&255 != 0 {255<<(j*8)} else {0})),
        ] { prop_assert_eq!(execute(imm(f,i),a,b),expected, "f={} i={}", f, i); }
    }
    #[test]
    fn zcmp_push_pop_roundtrip(rlist in 4u16..16, spimm in 0u16..4, values in prop::collection::vec(any::<u32>(), 13)) {
        let push = 0xb802u16 | (rlist << 4) | (spimm << 2);
        let pop = 0xba02u16 | (rlist << 4) | (spimm << 2);
        let mut bus = Ram::new();
        bus.load(0,&push.to_le_bytes()); bus.load(2,&pop.to_le_bytes());
        let mut h = Hart::new(Hazard3Config::default());
        h.set_reg(2,512);
        let regs = [1,8,9,18,19,20,21,22,23,24,25,26,27];
        for (&r,&v) in regs.iter().zip(values.iter()) { h.set_reg(r,v); }
        let mut cache=DecodeCache::new();
        prop_assert_eq!(h.step(&mut bus,&(),&mut cache),StepOutcome::Retired);
        for &r in &regs { h.set_reg(r,0); }
        prop_assert_eq!(h.step(&mut bus,&(),&mut cache),StepOutcome::Retired);
        prop_assert_eq!(h.reg(2),512);
        let n=if rlist==15 {13} else {rlist-3};
        for i in 0..n as usize {prop_assert_eq!(h.reg(regs[i]), values[i]);}
    }
}
