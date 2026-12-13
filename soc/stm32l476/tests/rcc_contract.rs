use essiun_core::time::Tick;
use essiun_stm32l476::{
    rcc::{Rcc, reg::*},
    usart::UsartId::*,
};
#[test]
fn msi_source_and_range() {
    let mut r = Rcc::new(true);
    assert_eq!(r.read(CR), 0x63);
    r.write(CR, 0xb1, !0);
    assert_eq!(r.hclk_hz(), 4_000_000);
    for (i, khz) in [
        100, 200, 400, 800, 1000, 2000, 4000, 8000, 16000, 24000, 32000, 48000,
    ]
    .into_iter()
    .enumerate()
    {
        r.write(CR, (i as u32) << 4 | 9, !0);
        assert_eq!(r.hclk_hz(), khz * 1000);
    }
    r.write(CR, 0xc9, !0);
    assert!(r.unsupported().unwrap().contains("MSI"));
}
#[test]
fn ready_and_kernel_clocks() {
    let mut r = Rcc::new(true);
    r.write(CR, 0x163, !0);
    r.write(CFGR, 1 | 8 << 4 | 5 << 8 | 4 << 11, !0);
    assert_eq!(r.sysclk_hz(), 4_000_000);
    r.sync(Tick(100));
    assert_eq!(r.read(CFGR) & 15, 5);
    assert_eq!(r.hclk_hz(), 8_000_000);
    assert_eq!(r.kernel_hz(Usart1), 4_000_000);
    assert_eq!(r.kernel_hz(Usart2), 2_000_000);
    r.write(BDCR, 1, !0);
    r.sync(Tick(200));
    r.write(CCIPR, 1 | 2 << 2 | 3 << 10, !0);
    assert_eq!(r.kernel_hz(Usart1), 16_000_000);
    assert_eq!(r.kernel_hz(Usart2), 16_000_000);
    assert_eq!(r.kernel_hz(Lpuart1), 32768);
    r.write(CR, 0x167, !0);
    assert_eq!(r.read(CR) & 4, 4);
    r.write(BDCR, 0, !0);
    assert_eq!(r.read(CR) & 4, 0);
}
#[test]
fn absent_crystals_and_bad_pll() {
    let mut r = Rcc::new(false);
    r.write(BDCR, 1, !0);
    r.write(CR, 0x10063, !0);
    r.sync(Tick(1000));
    assert_eq!(r.read(BDCR) & 2 | r.read(CR) & 0x20000, 0);
    r.write(PLLCFGR, 1 | 7 << 8 | 1 << 24, !0);
    r.write(CR, 0x1000063, !0);
    assert!(r.unsupported().unwrap().contains("PLL"));
}

#[test]
fn pll_outputs_and_input_limits() {
    let mut r = Rcc::new(true);
    r.write(CR, 0x163, !0);
    r.write(
        PLLCFGR,
        2 | 1 << 4 | 24 << 8 | 1 << 16 | 1 << 20 | 1 << 21 | 1 << 24 | 2 << 25 | 8 << 27,
        !0,
    );
    r.write(CR, 0x01000163, !0);
    r.write(CFGR, 3, !0);
    r.sync(Tick(100));
    assert_eq!(r.pll_p_hz(), Some(24_000_000));
    assert_eq!(r.pll_q_hz(), Some(48_000_000));
    assert_eq!(r.pll_hz(), Some(32_000_000));
    assert_eq!(r.sysclk_hz(), 32_000_000);
    for cfg in [1 | 1 << 4 | 80 << 8, 1 | 8 << 8, 2 | 30 << 8, 1 | 87 << 8] {
        let mut bad = Rcc::new(false);
        bad.write(PLLCFGR, cfg | 1 << 24, !0);
        assert!(bad.unsupported().is_none());
        bad.write(CR, 0x01000163, !0);
        assert!(bad.unsupported().unwrap().contains("PLL"));
    }
}
#[test]
fn unavailable_features_are_explicit() {
    for (bit, label) in [(2, "LSERDY"), (26, "PLLSAI1"), (28, "PLLSAI2")] {
        let mut r = Rcc::new(false);
        r.write(CR, 0x63 | 1 << bit, !0);
        assert!(r.unsupported().unwrap().contains(label));
    }
}
#[test]
fn kernel_only_hsi_and_lsi_have_independent_gates() {
    let mut r = Rcc::new(false);
    r.write(CR, 0xa63, !0);
    r.write(CCIPR, 2 << 4, !0);
    r.write(CSR, 0x701, !0);
    assert_eq!(r.msi_hz(), 8_000_000);
    assert_eq!(r.kernel_hz(Usart3), 0);
    assert_eq!(r.read(CSR) & 2, 0);
    r.sync(Tick(10));
    assert_eq!(r.kernel_hz(Usart3), 16_000_000);
    assert_eq!(r.read(CSR) & 2, 2);
    r.write(CR, 0x63, !0);
    assert_eq!(r.kernel_hz(Usart3), 0);
}

#[test]
fn independent_ccipr_muxes() {
    let mut r = Rcc::new(true);
    r.write(CR, 0x163, !0);
    r.write(BDCR, 1, !0);
    r.write(CFGR, 5 << 8 | 4 << 11, !0);
    r.sync(Tick(100));
    for (id, shift, pclk) in [
        (Usart1, 0, 2000000),
        (Usart2, 2, 1000000),
        (Usart3, 4, 1000000),
        (Lpuart1, 10, 1000000),
    ] {
        for (sel, expected) in [pclk, 4000000, 16000000, 32768].into_iter().enumerate() {
            r.write(CCIPR, (sel as u32) << shift, !0);
            assert_eq!(r.kernel_hz(id), expected);
        }
    }
}

#[test]
fn pll_output_gates_are_writable_after_lock() {
    let mut r = Rcc::new(true);
    let cfg = 1 | 40 << 8;
    r.write(PLLCFGR, cfg, !0);
    r.write(CR, 0x0100_0063, !0);
    r.sync(Tick(100));
    assert_ne!(r.read(CR) & (1 << 25), 0);
    assert_eq!(r.pll_hz(), None);
    r.write(PLLCFGR, !0, !0);
    assert_eq!(r.read(PLLCFGR), cfg | 0x0111_0000);
    r.write(CFGR, 3, !0);
    r.sync(Tick(200));
    assert_eq!(r.sysclk_hz(), 80_000_000);
    r.write(PLLCFGR, 0, !0);
    assert_eq!(r.read(PLLCFGR), cfg | 1 << 24);
}

#[test]
fn msi_range_is_locked_during_startup() {
    let mut r = Rcc::new(true);
    r.write(CR, 0x161, !0);
    r.write(CFGR, 1, !0);
    r.sync(Tick(100));
    r.write(CR, 0x160, !0);
    r.write(CR, 0x171, !0);
    assert_eq!(r.read(CR) & 3, 1);
    r.write(CR, 0x171, !0);
    assert!(r.unsupported().is_none());
    r.write(CR, 0x161, !0);
    assert!(r.unsupported().unwrap().contains("MSIRANGE"));
    assert_eq!(r.read(CR) & 0xf0, 0x70);
}

#[test]
fn standby_range_is_restricted_even_when_cr_selects_range() {
    for range in 0..16 {
        let mut r = Rcc::new(true);
        r.write(CR, 0x69, !0);
        r.write(CSR, range << 8, !0);
        if (4..=7).contains(&range) {
            assert!(r.unsupported().is_none());
        } else {
            assert!(r.unsupported().unwrap().contains("MSISRANGE"));
        }
    }
}

#[test]
fn sai_plls_lock_independently_and_share_input() {
    let mut r = Rcc::new(false);
    r.write(PLLCFGR, 1, !0);
    for off in [PLLSAI1CFGR, PLLSAI2CFGR] {
        r.write(off, 0x01001400, !0);
    }
    r.write(CR, 0x14000063, !0);
    assert_eq!(r.unsupported(), None);
    r.write(PLLCFGR, 2, !0);
    r.write(PLLSAI1CFGR, 0, !0);
    assert_eq!(r.read(PLLCFGR) & 3, 1);
    assert_eq!(r.read(PLLSAI1CFGR), 0x1400);
    r.sync(Tick(31));
    assert_eq!(r.read(CIFR) & 192, 0);
    r.sync(Tick(32));
    assert_eq!(r.read(CIFR) & 192, 192);
    r.write(CR, 0x10000063, !0);
    assert_eq!(r.read(CR) & 0x3c000000, 0x30000000);
}

#[test]
fn sai_output_dividers_and_limits() {
    let mut r = Rcc::new(false);
    r.write(PLLCFGR, 1, !0);
    r.write(
        PLLSAI1CFGR,
        28 << 8 | 1 << 16 | 1 << 20 | 2 << 21 | 1 << 24 | 3 << 25,
        !0,
    );
    r.write(PLLSAI2CFGR, 34 << 8 | 3 << 16 | 1 << 24, !0);
    r.write(CR, 0x14000063, !0);
    assert_eq!(r.pllsai1_p_hz(), Some(16_000_000));
    assert_eq!(r.pllsai1_q_hz(), Some(18_666_666));
    assert_eq!(r.pllsai1_hz(), Some(14_000_000));
    assert_eq!(r.pllsai2_p_hz(), Some(8_000_000));
    assert_eq!(r.pllsai2_hz(), Some(68_000_000));
    for (src, n) in [(1, 7), (1, 15), (1, 87), (2, 22), (2 | 4 << 4, 30)] {
        let mut r = Rcc::new(false);
        r.write(PLLCFGR, src, !0);
        r.write(PLLSAI1CFGR, n << 8, !0);
        r.write(CR, 0x04000163, !0);
        assert!(r.unsupported().unwrap().contains("PLLSAI1"));
    }
}
