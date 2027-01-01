mod common;
use common::*;
use mimop::{state::SaveState, time::Tick};
const D: u32 = 0x52001000;
const A: u32 = 0x24000000;
const B: u32 = 0x30000000;
fn setup(b: &mut Bus, regs: &[(u32, u32)]) {
    w(b, R + 0xd4, 17);
    for &(off, v) in regs {
        w(b, D + off, v);
    }
}
#[test]
fn fill_watermark_suspend_abort_and_restore() {
    // RM0433 §§18.3.15–18, 18.5.1–3.
    let mut s = program(&[0xe7fe]);
    setup(
        s.bus_mut(),
        &[
            (52, 2),
            (56, 0xf800),
            (60, B),
            (64, 1),
            (68, 0x20002),
            (72, 1),
            (76, 0x301),
            (0, 0x30601),
        ],
    );
    s.run_until(Tick(8));
    assert_eq!(s.cpu_read32(B), Ok(0xf800f800));
    assert_eq!(s.cpu_read32(D + 4), Ok(4));
    assert!(s.bus().irq_line(90));
    s.cpu_write32(D, 0x30603).unwrap();
    s.run_until(Tick(100));
    assert_eq!(s.cpu_read32(B + 8), Ok(0));
    let mut copy = s.fork().unwrap();
    s.cpu_write32(D, 0x30601).unwrap();
    copy.cpu_write32(D, 0x30601).unwrap();
    s.run_until(Tick(140));
    while copy.current_tick() < Tick(140) {
        assert!(copy.step_one());
    }
    assert!(s.save_state().unwrap() == copy.save_state().unwrap());
    assert_eq!(s.cpu_read32(B + 8), Ok(0xf800));
    assert_eq!(s.cpu_read32(D + 4), Ok(6));
    s.cpu_write32(D + 8, 6).unwrap();
    s.cpu_write32(D, 0x30001).unwrap();
    s.cpu_write32(D, 4).unwrap();
    s.run_until(Tick(200));
    assert_eq!(s.cpu_read32(D + 4), Ok(0));
}
#[test]
fn clut_blending_and_mdma_completion() {
    // RM0433 §§18.3.6–8, Table 106. AL44 nibble order and alpha replacement.
    let mut b = bus();
    w(&mut b, A, 0xffff0000);
    setup(&mut b, &[(44, A), (28, 0x26)]);
    b.sync(Tick(4));
    assert_eq!(r(&mut b, D + 4), 16);
    assert_eq!(r(&mut b, D + 1024), 0xffff0000);
    w(&mut b, A + 4, 0xf0);
    w(&mut b, A + 8, 0xff0000ff);
    let c = 0x52000040;
    for (o, v) in [
        (16, 0x100c0aaa),
        (20, 4),
        (24, B),
        (28, B + 4),
        (40, 25),
        (12, 1),
    ] {
        w(&mut b, c + o, v);
    }
    setup(
        &mut b,
        &[
            (12, A + 4),
            (20, A + 8),
            (28, 0x80010006),
            (60, B),
            (68, 0x10001),
            (0, 0x20001),
        ],
    );
    b.sync(Tick(30));
    assert_eq!(r(&mut b, B), 0xff80007f);
    assert_eq!(r(&mut b, B + 4), 0xff80007f);
}
#[test]
fn input_formats_and_errors() {
    // RM0433 Tables 136, 140, 144 and §18.3.13.
    for (cm, pixel) in [
        (0, 0xffff0000),
        (1, 0xff0000),
        (2, 0xf800),
        (3, 0xfc00),
        (4, 0xff00),
        (5, 0),
        (6, 0xf0),
        (7, 0xff00),
        (8, 0),
        (9, 255),
        (10, 15),
    ] {
        let mut b = bus();
        w(&mut b, A, pixel);
        setup(
            &mut b,
            &[
                (1024, 0xffff0000),
                (12, A),
                (28, cm),
                (32, 0xff0000),
                (60, B),
                (68, 0x20001),
                (0, 0x10001),
            ],
        );
        b.sync(Tick(16));
        assert_eq!(r(&mut b, B), 0xffff0000, "CM={cm}");
    }
    for (css, n) in [(0, 1), (1, 2), (2, 4)] {
        let mut b = bus();
        w(&mut b, A, 0x80);
        w(&mut b, A + n * 64, 128);
        w(&mut b, A + n * 64 + 64, 128);
        setup(
            &mut b,
            &[
                (12, A),
                (28, 11 | css << 18),
                (60, B),
                (68, 0x100001),
                (0, 0x10001),
            ],
        );
        b.sync(Tick(100));
        assert_eq!(r(&mut b, B), 0xff808080);
    }
    let mut b = bus();
    setup(&mut b, &[(0, 0x2001)]);
    assert_eq!(r(&mut b, D + 4), 32);
    assert!(b.irq_line(90));
}

#[test]
fn output_formats_and_access_faults() {
    // RM0433 §§18.3.8–10, 18.3.17. RBS maps opaque red to blue.
    for (cm, word) in [(0, 0xff0000ff), (1, 255), (2, 31), (3, 0x801f), (4, 0xf00f)] {
        let mut b = bus();
        w(&mut b, A, 0xffff0000);
        setup(
            &mut b,
            &[
                (12, A),
                (52, cm | 1 << 21),
                (60, B),
                (68, 0x10001),
                (0, 0x10001),
            ],
        );
        b.sync(Tick(5));
        assert_eq!(r(&mut b, B), word);
    }
    let mut b = bus();
    setup(
        &mut b,
        &[(12, 0x20000000), (60, B), (68, 0x10001), (0, 0x101)],
    );
    b.sync(Tick(1));
    assert_eq!(r(&mut b, D + 4), 1);
    assert!(b.irq_line(90));
    w(&mut b, R + 0x7c, 16);
    w(&mut b, R + 0x7c, 0);
    assert_eq!(r(&mut b, D + 4), 0);
}

#[test]
fn fixed_layers_and_alpha_modulation() {
    // RM0433 §§18.3.6–7, 18.3.13. Blend red over blue with fixed FG, then fixed BG.
    for mode in [4, 5] {
        let mut b = bus();
        w(&mut b, A, 0x80ff0000);
        w(&mut b, A + 4, 0xff0000ff);
        let alpha = if mode == 4 { 0x80010000 } else { 0xff020000 };
        setup(
            &mut b,
            &[
                (12, A),
                (20, A + 4),
                (28, alpha),
                (32, 0xff0000),
                (40, 255),
                (60, B),
                (68, 0x10001),
                (0, mode << 16 | 1),
            ],
        );
        b.sync(Tick(2));
        assert_eq!(r(&mut b, B), 0xff80007f);
    }
}

#[test]
fn packed_rgb_clut_and_partitioned_copy() {
    // RM0433 Table 139 and §18.3.13. A palette entry straddles two bus words.
    let mut s = program(&[0xe7fe]);
    let b = s.bus_mut();
    w(b, A, 0x44332211);
    w(b, A + 4, 0x88776655);
    setup(b, &[(44, A), (28, 0x135)]);
    s.run_until(Tick(3));
    assert_eq!(s.cpu_read32(D + 1028).unwrap() & 0xffffff, 0x665544);
    setup(
        s.bus_mut(),
        &[
            (12, A),
            (28, 0),
            (60, B),
            (68, 0x80008),
            (72, 3),
            (0, 0x601),
        ],
    );
    let mut resumed = s.fork().unwrap();
    let mut full = s.fork().unwrap();
    while s.current_tick() < Tick(100) {
        assert!(s.step_one());
    }
    full.run_until(Tick(100));
    let mut seed = 0x23456789u32;
    let mut tick = 3;
    while tick < 100 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        tick = (tick + 1 + u64::from(seed % 13)).min(100);
        resumed.run_until(Tick(tick));
        if tick < 20 {
            resumed = resumed.fork().unwrap();
        }
    }
    assert_eq!(s.cpu_read32(B + 4), Ok(0x88776655));
    for mut other in [full, resumed] {
        assert_eq!(other.cpu_read32(B + 4), Ok(0x88776655));
        assert!(s.save_state().unwrap() == other.save_state().unwrap());
    }
}
