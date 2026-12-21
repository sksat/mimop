mod common;
use essiun_bmp::{DapTarget, serve};
use essiun_core::arm::core_debug::*;
use essiun_stm32h743::system::bmp::Target;

fn target() -> Target {
    Target::new(common::program(&[0x3001, 0xe7fd]))
}
fn read(t: &mut Target, ap: u8, a: u32) -> u32 {
    let mut b = [0; 4];
    assert!(t.read(ap, a, &mut b), "{a:x}");
    u32::from_le_bytes(b)
}
fn write(t: &mut Target, a: u32, v: u32) {
    assert!(t.write(0, a, &v.to_le_bytes()), "{a:x}")
}
fn reg(t: &mut Target, id: u32) -> u32 {
    write(t, DCRSR_ADDR, id);
    read(t, 0, DCRDR_ADDR)
}
#[test]
fn discovery() {
    let mut out = vec![];
    let mut t = serve(target(), &b"!HL0000000450000000#!Hd00ff0004#"[..], &mut out).unwrap();
    assert!(out.ends_with(b"&Kf0000000#"));
    for (i, id, base) in [
        (0, 0x84770001, 0xe00fe003),
        (1, 0x84770001, 0xe00fe003),
        (2, 0x54770002, 0xe00e0003),
    ] {
        let ap = Target::ap(i).unwrap();
        assert_eq!((ap.idr, ap.base), (id, base));
    }
    let root = Target::ap(0).unwrap().base & !4095;
    let entry = |t: &mut Target, base: u32, i: u32| {
        let e = read(t, 0, base + i * 4);
        assert_eq!(e & 3, 3);
        base.wrapping_add(e & !4095)
    };
    let m7 = entry(&mut t, root, 0);
    assert_eq!(m7, 0xe00ff000);
    assert_eq!(read(&mut t, 0, root + 4), 0);
    for (base, class, designer, part) in [
        (root, 1, 0x20, 0x450),
        (m7, 1, 0x43b, 0x4c7),
        (0xe000e000, 14, 0x43b, 12),
        (0xe0001000, 14, 0x43b, 2),
        (0xe0002000, 14, 0x43b, 14),
    ] {
        let p = |t: &mut Target, o| read(t, 0, base + o);
        assert_eq!(p(&mut t, 0xff4) >> 4, class);
        assert_ne!(p(&mut t, 0xfe8) & 8, 0);
        let mid = p(&mut t, 0xfe4);
        assert_eq!(p(&mut t, 0xfe0) | ((mid & 15) << 8), part);
        assert_eq!(
            p(&mut t, 0xfd0) << 8 | (p(&mut t, 0xfe8) & 7) << 4 | mid >> 4,
            designer
        );
    }
    for (i, page) in [0xe000e000, 0xe0001000, 0xe0002000].into_iter().enumerate() {
        assert_eq!(entry(&mut t, m7, i as u32), page)
    }
    assert_eq!(read(&mut t, 0, 0xe000ed00), 0x411fc271);
    assert_eq!(read(&mut t, 0, 0xe000ef40), 0x1011_0221);
}
#[test]
fn debug_apb() {
    let mut t = target();
    for o in [0, 4, 8, 0xff4, 0x1000, 0x1fe0, 0x4fcc, 0x13fcc] {
        assert_eq!(
            read(&mut t, 0, 0x5c000000 + o),
            read(&mut t, 2, 0xe00e0000 + o)
        )
    }
    assert_eq!(read(&mut t, 0, 0x5c001000) & 4095, 0x450);
    assert!(t.write(2, 0xe00e1004, &0x600000u32.to_le_bytes()));
    for (ap, a) in [(2, 0xe00e1004), (0, 0x5c001004)] {
        assert_eq!(read(&mut t, ap, a), 0x600000)
    }
    write(&mut t, 0x5c001004, 1);
    assert_eq!(read(&mut t, 2, 0xe00e1004), 1);
}
#[test]
fn run_control() {
    let mut t = target();
    write(&mut t, DHCSR_ADDR, 0xa05f0003);
    assert_ne!(read(&mut t, 0, DHCSR_ADDR) & dhcsr::S_HALT, 0);
    assert_eq!(reg(&mut t, 15), 0x08000100);
    assert_eq!(reg(&mut t, 13), 0x20005000);
    for (id, v) in [(0x40, 123), (0x21, 0x40000000), (0x14, 0x01018001)] {
        write(&mut t, DCRDR_ADDR, v);
        write(&mut t, DCRSR_ADDR, id | 0x10000);
        assert_eq!(reg(&mut t, id), v);
    }
    write(&mut t, DCRDR_ADDR, 0x01018101);
    write(&mut t, DCRSR_ADDR, 0x10014);
    assert_eq!(reg(&mut t, 0x14), 0x01018001);
    write(&mut t, FP_COMP_BASE, 0x08000103);
    write(&mut t, FP_CTRL_ADDR, 1);
    assert_eq!(read(&mut t, 0, FP_CTRL_ADDR) & 3, 0);
    write(&mut t, FP_CTRL_ADDR, 3);
    write(&mut t, DHCSR_ADDR, 0xa05f0001);
    assert!(!t.poll());
    assert_eq!(reg(&mut t, 15), 0x08000102);
    write(&mut t, DHCSR_ADDR, 0xa05f0005);
    assert_eq!(reg(&mut t, 15), 0x08000100);
    write(&mut t, DEMCR_ADDR, 1);
    write(&mut t, 0xe000ed0c, 0x05fa0004);
    assert_ne!(read(&mut t, 0, DHCSR_ADDR) & dhcsr::S_HALT, 0);
    assert_eq!(reg(&mut t, 15), 0x08000100);
    assert_eq!(reg(&mut t, 0), 0);
}

#[test]
fn systick_observation_preserves_countflag() {
    let mut t = target();
    write(&mut t, 0xe000e014, 2);
    write(&mut t, 0xe000e010, 5);
    assert!(t.poll());
    for _ in 0..2 {
        assert_eq!(read(&mut t, 0, 0xe000e010), 0x10005)
    }
    assert_eq!(read(&mut t, 0, 0xe000e01c), 0x3e8);
}

#[test]
fn trace_discovery() {
    let mut t = target();
    for (ap, base) in [(0, 0x5c000000), (2, 0xe00e0000), (0, 0xe00e0000)] {
        let mut offsets = vec![];
        for i in 0..16 {
            let entry = read(&mut t, ap, base + i * 4);
            if entry == 0 {
                break;
            }
            assert_eq!(entry & 3, 3);
            offsets.push(entry & !4095);
        }
        assert_eq!(offsets, [0x1000, 0x3000, 0x4000, 0x13000, 0x15000]);
        for o in [0x4000, 0x13000] {
            assert_eq!(read(&mut t, ap, base + o + 0xfcc), 0x12);
            assert_eq!(read(&mut t, ap, base + o + 0xff4), 0x90);
        }
    }
}
