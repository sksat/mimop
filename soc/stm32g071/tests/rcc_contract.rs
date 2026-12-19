use essiun_core::bus::BusAccessor;
use essiun_stm32g071::bus::Stm32g071Bus;
use essiun_stm32g071::rcc::{Rcc, reg};
use essiun_stm32g071::system::Stm32g071System;

#[test]
fn power_on_reset_registers_and_rmvf() {
    let mut r = Rcc::new(None);
    for (offset, expected) in [
        (reg::ICSCR, 0x0000_4040),
        (reg::AHBENR, 0x0000_0100),
        (0x48, 0x0005_1301),
        (0x4c, 0xff7e_4c33),
        (0x50, 0x0017_d801),
        (reg::CSR, (1 << 26) | (1 << 27)),
    ] {
        assert_eq!(r.read(offset), expected, "RCC offset {offset:#x}");
    }
    r.write(reg::CSR, 1 << 23, u32::MAX);
    assert_eq!(r.read(reg::CSR) & 0xfe00_0000, 0);
}

#[test]
fn pll_uses_undivided_hsi_and_encoded_r_divisor() {
    let mut r = Rcc::new(None);
    assert_eq!(r.read(reg::CR), 0x500);
    r.write(reg::CR, 0x500 | (3 << 11), u32::MAX);
    for (encoding, expected) in [
        (0, None),
        (1, Some(64_000_000)),
        (2, Some(42_666_666)),
        (3, Some(32_000_000)),
        (4, Some(25_600_000)),
        (5, Some(21_333_333)),
        (6, Some(18_285_714)),
        (7, Some(16_000_000)),
    ] {
        r.write(
            reg::PLLCFGR,
            2 | (8 << 8) | (1 << 28) | (encoding << 29),
            u32::MAX,
        );
        assert_eq!(r.pll_hz(), expected, "PLLR={encoding}");
    }
    r.write(reg::PLLCFGR, 2 | (8 << 8) | (1 << 28), u32::MAX);
    r.write(reg::CR, 0x0100_0500, u32::MAX);
    assert_eq!(r.read(reg::CR) & (1 << 25), 0);
}

#[test]
fn pll_n_and_input_ranges_reject_invalid_configurations() {
    let mut r = Rcc::new(None);
    for n in [0, 7, 87, 127] {
        r.write(reg::PLLCFGR, 2 | (n << 8) | (1 << 28) | (1 << 29), u32::MAX);
        assert_eq!(r.pll_hz(), None, "PLLN={n}");
    }
    r.write(
        reg::PLLCFGR,
        2 | (6 << 4) | (24 << 8) | (1 << 28) | (7 << 29),
        u32::MAX,
    );
    assert_eq!(r.pll_hz(), None);
}

#[test]
fn pll_p_and_q_fields_do_not_feed_sysclk() {
    let mut r = Rcc::new(None);
    let base = 2 | (8 << 8) | (1 << 28) | (1 << 29);
    r.write(reg::PLLCFGR, base, u32::MAX);
    assert_eq!(r.pll_hz(), Some(64_000_000));
    r.write(reg::PLLCFGR, base | (3 << 17) | (4 << 25), u32::MAX);
    assert_eq!(r.pll_hz(), Some(64_000_000));
}

#[test]
fn sixty_four_mhz_switch_updates_usart_and_systick_timebase() {
    let mut s = Stm32g071System::new(None);
    let b = s.bus_mut();
    b.write32(&(), 0x4002_103c, 1 << 17).unwrap();
    b.write32(&(), 0x4000_440c, 16).unwrap();
    assert_eq!(b.usart[1].frame_ticks(), Some(160));
    assert_eq!(b.hclk_hz() / 8, 2_000_000);
    s.scs_mut().write(0xe000_e014, 7, 0);
    s.scs_mut().write(0xe000_e010, 7, 0);
    let systick_ticks = s.scs_mut().systick.next_fire();
    let reset_period_ps = systick_ticks * 1_000_000_000_000 / s.bus_mut().hclk_hz() as u64;
    let b = s.bus_mut();
    b.write32(&(), 0x4002_2000, 0x602).unwrap();
    b.write32(&(), 0x4002_100c, 0x3000_0802).unwrap();
    b.write32(&(), 0x4002_1000, 0x0100_0500).unwrap();
    b.write32(&(), 0x4002_1008, 2 | (5 << 12)).unwrap();
    assert_eq!(b.hclk_hz(), 64_000_000);
    assert_eq!(b.usart[1].frame_ticks(), Some(640));
    assert_eq!(b.hclk_hz() / 8, 8_000_000);
    assert!(b.halt_reason().is_none());
    let pll_period_ps = systick_ticks * 1_000_000_000_000 / b.hclk_hz() as u64;
    assert_eq!(reset_period_ps, 4 * pll_period_ps);
}

#[test]
fn hsi_divider_pll_switch_and_apb_prescaler() {
    let mut b = Stm32g071Bus::new(None);
    assert_eq!(b.hclk_hz(), 16_000_000);
    assert_eq!(b.pclk_hz(), 16_000_000);
    b.write32(&(), 0x4002_1000, 0x500 | 1 << 11).unwrap();
    assert_eq!(b.hclk_hz(), 8_000_000);
    b.write32(&(), 0x4002_1000, 0x500).unwrap();
    b.write32(&(), 0x4002_2000, 0x602).unwrap();
    b.write32(&(), 0x4002_100c, 0x3000_0802).unwrap();
    b.write32(&(), 0x4002_1000, 0x0100_0500).unwrap();
    assert_ne!(b.read32(&(), 0x4002_1000).unwrap() & (1 << 25), 0);
    b.write32(&(), 0x4002_1008, 2 | 4 << 12).unwrap();
    assert_eq!(b.hclk_hz(), 64_000_000);
    assert_eq!(b.pclk_hz(), 32_000_000);
    assert!(b.halt_reason().is_none());
}

#[test]
fn invalid_pll_and_unsupported_clock_source() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_100c, 0x1000_0102).unwrap();
    b.write32(&(), 0x4002_1000, 0x0100_0500).unwrap();
    assert_eq!(b.read32(&(), 0x4002_1000).unwrap() & (1 << 25), 0);
    b.write32(&(), 0x4002_1054, 1 << 2).unwrap();
    assert!(b.halt_reason().unwrap().contains("CCIPR"));
}

#[test]
fn latency_violation_halts() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_100c, 0x3000_0802).unwrap();
    b.write32(&(), 0x4002_1000, 0x0100_0500).unwrap();
    b.write32(&(), 0x4002_1008, 2).unwrap();
    assert_eq!(b.halt_reason(), None);
    assert_eq!(b.take_op_limits()[0].0, "STM32G071 FLASH latency for HCLK");
}

#[test]
fn range_two_rejects_hclk_above_sixteen_mhz() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_103c, 1 << 28).unwrap();
    b.write32(&(), 0x4000_7000, 2 << 9).unwrap();
    b.write32(&(), 0x4002_2000, 0x602).unwrap();
    b.write32(&(), 0x4002_100c, 0x3000_0802).unwrap();
    b.write32(&(), 0x4002_1000, 0x0100_0500).unwrap();
    b.write32(&(), 0x4002_1008, 2).unwrap();
    assert!(
        b.take_op_limits()
            .iter()
            .any(|(kind, _)| kind == "STM32G071 VOS range for HCLK")
    );
}

#[test]
fn pllsrc_requires_a_ready_input() {
    for (source, hse, enables, expected) in [
        (0, Some(8_000_000), 0x10100, None),
        (1, Some(8_000_000), 0x10100, None),
        (2, None, 0, None),
        (2, None, 0x100, Some(64_000_000)),
        (3, None, 0x10100, None),
        (3, Some(8_000_000), 0x100, None),
        (3, Some(8_000_000), 0x10100, Some(32_000_000)),
    ] {
        let mut r = Rcc::new(hse);
        r.write(reg::PLLCFGR, 0x3303_0800 | source, !0);
        r.write(reg::CR, (1 << 24) | enables, !0);
        assert_eq!(
            r.read(reg::CR) & (1 << 25) != 0,
            expected.is_some(),
            "PLLSRC={source}"
        );
        assert_eq!(r.pll_hz(), expected);
    }
}

// RM0444 RCC_CR: HSION / HSEON cannot be cleared while the oscillator
// clocks SYSCLK through the PLL.
#[test]
fn oscillator_feeding_the_system_clock_stays_on() {
    for (source, hse, enables, keep) in [
        (2, None, 0x100, 1 << 8),
        (3, Some(8_000_000), 0x10000, 1 << 16),
    ] {
        let mut r = Rcc::new(hse);
        r.write(reg::PLLCFGR, 0x3303_0800 | source, !0);
        r.write(reg::CR, (1 << 24) | enables, !0);
        r.write(reg::CFGR, 2, !0);
        assert_eq!(r.read(reg::CFGR) >> 3 & 7, 2, "PLLSRC={source}");
        r.write(reg::CR, 1 << 24, !0);
        assert_ne!(r.read(reg::CR) & keep, 0, "PLLSRC={source}");
        assert_ne!(r.read(reg::CR) & (1 << 25), 0, "PLLSRC={source}");
        assert!(r.pll_hz().is_some());
    }
}
