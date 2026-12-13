mod common;
use common::*;
#[test]
fn oscillators() {
    let mut b = Bus::new(None, false);
    assert_eq!(b.rcc().clocks().cpu_hz, 64_000_000);
    assert_eq!(r(&mut b, R) & 0xc025, 0xc025);
    w(&mut b, R, 0x10019);
    w(&mut b, R + 16, 2);
    assert_eq!(r(&mut b, R) & 0x20000, 0);
    assert_eq!(r(&mut b, R + 16) & 56, 0);
    assert_eq!(b.rcc().clocks().cpu_hz, 8_000_000);
    w(&mut b, R, 129);
    w(&mut b, R + 16, 1);
    assert_eq!(b.rcc().clocks().cpu_hz, 4_000_000);
    assert_eq!(b.take_unsupported(), None);
}
#[test]
fn four_domains() {
    let mut b = bus();
    pll(&mut b);
    w(&mut b, R, 0x1050001);
    assert_eq!(r(&mut b, R) & 0x2020000, 0x2020000);
    w(&mut b, R + 16, 3);
    assert_eq!(r(&mut b, R + 16) & 63, 27);
    let c = b.rcc().clocks();
    assert_eq!(
        [
            c.sys_hz, c.cpu_hz, c.hclk_hz, c.pclk1_hz, c.pclk2_hz, c.pclk3_hz, c.pclk4_hz
        ],
        [400, 400, 200, 100, 100, 200, 200].map(|x| x * 1_000_000)
    );
    assert_eq!(b.take_unsupported(), None);
    w(&mut b, R + 24, 0x840);
    w(&mut b, R + 32, 0x50);
    let c = b.rcc().clocks();
    assert_eq!(
        (c.cpu_hz, c.pclk3_hz, c.pclk4_hz),
        (200000000, 100000000, 50000000)
    );
    w(&mut b, R + 24, 0);
    halt(&mut b, "HCLK");
}
#[test]
fn illegal_pll() {
    for (o, v, msg) in [
        (0, 1 << 26, "PLL2ON"),
        (0, 1 << 28, "PLL3ON"),
        (0x28, 2, "DIVM1"),
        (0x2c, 0x1000c, "RGE"),
        (0x2c, 0x10006, "VCO"),
        (0x30, 399 | (2 << 9), "DIVP1"),
    ] {
        let mut b = bus();
        pll(&mut b);
        w(&mut b, R + o, v);
        if o != 0 {
            w(&mut b, R, 0x1050001)
        }
        halt(&mut b, msg);
    }
    let mut b = bus();
    w(&mut b, R + 52, 8);
    w(&mut b, R + 44, 1);
    halt(&mut b, "FRAC");
}
#[test]
fn mux_validation_at_enable() {
    let mut b = bus();
    w(&mut b, R + 0x54, 2);
    assert_eq!(b.take_unsupported(), None);
    w(&mut b, R + 0xe8, 1 << 18);
    halt(&mut b, "USART234578SEL");
}

#[test]
fn voltage_limits_at_switch() {
    for (scale, n) in [(1, 400), (2, 300), (3, 200)] {
        for extra in [0, 1] {
            let mut b = bus();
            pll(&mut b);
            w(&mut b, P + 24, (4 - scale) << 14);
            w(&mut b, R + 48, (n + extra - 1) | 512);
            w(&mut b, R, 0x1050001);
            assert_eq!(b.take_unsupported(), None);
            w(&mut b, R + 16, 3);
            if extra == 0 {
                assert_eq!(b.take_unsupported(), None)
            } else {
                halt(&mut b, "CPU")
            }
        }
    }
}
#[test]
fn aliases_and_byte_lanes() {
    let mut b = bus();
    b.write8(&(), R + 7, 0xff).unwrap();
    assert_eq!(r(&mut b, R + 4), 0x7f000000);
    b.write8(&(), R + 15, 0xff).unwrap();
    assert_eq!(r(&mut b, R + 12), 0x3f000000);
    for (i, bit) in [1, 1, 1, 1, 8, 1, 2, 1, 2].into_iter().enumerate() {
        for start in [0xd4, 0xfc] {
            let a = R + start + i as u32 * 4;
            w(&mut b, a, bit);
            assert_eq!(r(&mut b, a + 0x60), bit);
            w(&mut b, a + 0x60, 0);
            assert_eq!(r(&mut b, a), 0);
        }
    }
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn pll_waits_for_the_requested_external_oscillator() {
    let mut b = bus();
    pll(&mut b);
    w(&mut b, R, 0x1040001);
    w(&mut b, R + 16, 3);
    assert_eq!(r(&mut b, R) & 0x2020000, 0);
    assert_eq!(r(&mut b, R + 16) & 56, 0);
    w(&mut b, R, 0x1050001);
    assert_eq!(r(&mut b, R + 16) & 56, 24);
    assert_eq!(b.take_unsupported(), None);
}
