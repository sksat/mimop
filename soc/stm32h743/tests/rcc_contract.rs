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

#[test]
fn backup_domain_protection_and_reset() {
    let mut b = bus();
    let bd = R + 0x70;
    w(&mut b, bd, 0x8101);
    assert_eq!(r(&mut b, bd), 0);
    w(&mut b, P, 1 << 8);
    w(&mut b, bd, 0x8101);
    assert_eq!(r(&mut b, bd), 0x8101);
    assert_eq!(b.take_unsupported(), None);
    let mut b = bus().with_lse(32_768);
    w(&mut b, P, 1 << 8);
    w(&mut b, bd, 0x8101);
    assert_eq!(r(&mut b, bd), 0x8103);
    w(&mut b, bd, 0x8201);
    assert_eq!(r(&mut b, bd), 0x8103);
    w(&mut b, P, 0);
    w(&mut b, bd, 1 << 16);
    assert_eq!(r(&mut b, bd), 0x8103);
    w(&mut b, P, 1 << 8);
    w(&mut b, bd, 0x18101);
    assert_eq!(r(&mut b, bd), 1 << 16);
    w(&mut b, bd, 0);
    assert_eq!(r(&mut b, bd), 0);
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn internal_oscillator_ready_follows_enable() {
    let mut b = bus();
    for (addr, bit) in [(R + 0x74, 1), (R, 1 << 12)] {
        w(&mut b, addr, bit);
        assert_eq!(r(&mut b, addr) & (3 * bit), 3 * bit);
        w(&mut b, addr, 2 * bit);
        assert_eq!(r(&mut b, addr) & (3 * bit), 0);
    }
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn reset_causes_are_sticky_until_rmvf() {
    let mut b = bus();
    assert_eq!(r(&mut b, R + 0xd0), 0xfa0000);
    w(&mut b, R + 0x130, 1 << 16);
    assert_eq!(r(&mut b, R + 0xd0), 0);
    let mut s = program(&[0xe7fe]);
    s.cpu_write32(R + 0xd0, 1 << 16).unwrap();
    s.cpu_write32(P, 256).unwrap();
    s.cpu_write32(R + 0x70, 0x8200).unwrap();
    s.cpu_write32(0xe000ed0c, 0x05fa0004).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu_read32(R + 0xd0), Ok(0x1420000));
    assert_eq!(s.cpu_read32(R + 0x70), Ok(0x8200));
    assert_eq!(s.cpu_read32(P).unwrap() & 256, 0);
    s.reset().unwrap();
    assert_eq!(s.cpu_read32(R + 0xd0), Ok(0x1420000));
}

#[test]
fn freeze_configuration_storage() {
    let mut b = bus();
    for (offset, mask) in [(0x4c, 0x30010033), (0x50, 0xb13771c7), (0x58, 0x77e3ff07)] {
        w(&mut b, R + offset, u32::MAX);
        assert_eq!(r(&mut b, R + offset), mask);
    }
    w(&mut b, P, 0x64000);
    assert_eq!(r(&mut b, P), 0xf0064000);
    w(&mut b, P + 12, 0x3000002);
    assert_eq!(r(&mut b, P + 12) & 0x3000000, 0x3000000);
    w(&mut b, P + 24, 0xc000);
    assert_eq!(r(&mut b, P + 4), 0xe000);
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn lse_security_and_rtc_are_outside_the_clock_model() {
    let mut b = bus().with_lse(32_768);
    w(&mut b, P, 1 << 8);
    w(&mut b, R + 0x70, 0x8101);
    assert!(b.read32(&(), 0x5800_4000).is_err());
    w(&mut b, R + 0x70, 0x8121);
    halt(&mut b, "RCC_BDCR.LSECSSON");
}

#[test]
fn pll_range_selects_vco_at_shared_endpoint() {
    // 2 MHz reference and 400 MHz VCO are in both numeric ranges.
    for cfg in [0, 2, 4, 6] {
        let mut b = bus();
        pll(&mut b);
        w(&mut b, R + 0x30, 199 | (1 << 9));
        w(&mut b, R + 0x2c, 0x70000 | cfg);
        w(&mut b, R, 0x1050001);
        if matches!(cfg, 2 | 4) {
            assert_eq!(b.take_unsupported(), None);
        } else {
            halt(&mut b, "VCOSEL");
        }
    }
}
