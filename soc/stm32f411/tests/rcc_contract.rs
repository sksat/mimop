use essiun_stm32f411::rcc::reg;
use essiun_stm32f411::rcc::{PeripheralId, Rcc, bit};
#[test]
fn hpre_ppre_and_pll_frequencies() {
    let mut r = Rcc::new(Some(8_000_000));
    r.write(reg::CFGR, (8 << 4) | (4 << 10) | (5 << 13), !0);
    let c = r.clocks();
    assert_eq!(
        (c.hclk_hz, c.pclk1_hz, c.pclk2_hz),
        (8_000_000, 4_000_000, 2_000_000)
    );
    r.write(reg::PLLCFGR, 8 | (192 << 6) | (1 << 22), !0);
    r.write(reg::CR, 0x0101_0083, !0);
    r.write(reg::CFGR, 2, !0);
    assert_eq!(r.clocks().sysclk_hz, 96_000_000)
}
#[test]
fn source_switch_waits_and_cannot_be_disabled() {
    let mut r = Rcc::new(Some(8_000_000));
    r.write(reg::CFGR, 1, !0);
    assert_eq!(r.read(reg::CFGR) & 0xc, 0);
    r.write(reg::CR, 0x0001_0083, !0);
    assert_eq!(r.read(reg::CFGR) & 0xc, 4);
    r.write(reg::CR, 0x83, !0);
    assert_ne!(r.read(reg::CR) & (1 << 16), 0);
    r.write(reg::CFGR, 0, !0);
    r.write(reg::CR, 0, !0);
    assert_ne!(r.read(reg::CR) & 1, 0)
}
#[test]
fn lse_lsi_reset_flags_and_gates() {
    let mut r = Rcc::new(None).with_lse(false);
    r.write(reg::BDCR, 1, !0);
    assert_eq!(r.read(reg::BDCR) & 2, 0);
    r.write(reg::CSR, 1, !0);
    assert_ne!(r.read(reg::CSR) & 2, 0);
    r.write(reg::CSR, 1 << 24, !0);
    assert_eq!(r.read(reg::CSR) & 0xfe00_0000, 0);
    assert!(!r.clock_enabled(PeripheralId::GpioA));
    r.write(reg::AHB1ENR, 1, !0);
    assert!(r.clock_enabled(PeripheralId::GpioA));
    r.write(reg::AHB1RSTR, 1, !0);
    assert!(r.in_reset(PeripheralId::GpioA))
}
#[test]
fn hsebyp_locked_while_hse_on() {
    let mut r = Rcc::new(Some(8_000_000));
    r.write(reg::CR, 0x0001_0083, !0);
    r.write(reg::CR, 0x0005_0083, !0);
    assert_eq!(r.read(reg::CR) & (1 << 18), 0)
}

#[test]
fn pll_configuration_writes_wait_until_each_pll_is_off() {
    let mut r = Rcc::new(Some(8_000_000));
    let pll_config = 8 | (192 << 6) | bit::PLLCFGR_PLLSRC;
    r.write(reg::PLLCFGR, pll_config, !0);
    let pll_config = r.read(reg::PLLCFGR);
    let i2s_config = r.read(reg::PLLI2SCFGR);
    r.write(reg::CR, 0x0501_0083, !0);
    r.write(reg::CFGR, 2, !0);
    let clocks = r.clocks();

    r.write(reg::PLLCFGR, 0, !0);
    r.write(reg::PLLI2SCFGR, 0, !0);
    assert_eq!(r.read(reg::PLLCFGR), pll_config);
    assert_eq!(r.read(reg::PLLI2SCFGR), i2s_config);
    assert_eq!(r.clocks(), clocks);

    r.write(reg::CFGR, 0, !0);
    r.write(reg::CR, 0x83, !0);
    assert_eq!(r.read(reg::CR) & (bit::CR_PLLON | bit::CR_PLLI2SON), 0);
    r.write(reg::PLLCFGR, 0, !0);
    r.write(reg::PLLI2SCFGR, 0, !0);
    assert_ne!(r.read(reg::PLLCFGR), pll_config);
    assert_ne!(r.read(reg::PLLI2SCFGR), i2s_config);
}

#[test]
fn pll_sysclk_protects_its_input_and_invalid_sw_is_ignored() {
    let mut r = Rcc::new(Some(8_000_000));
    r.write(reg::PLLCFGR, 8 | (192 << 6) | (1 << 22), !0);
    r.write(reg::CR, 0x0101_0083, !0);
    r.write(reg::CFGR, 2, !0);
    assert_eq!(r.read(reg::CFGR) & 0xc, 8);
    r.write(reg::CR, 0x0100_0083, !0);
    assert_ne!(r.read(reg::CR) & (1 << 16), 0);
    r.write(reg::CR, 0x0001_0083, !0);
    assert_ne!(r.read(reg::CR) & (1 << 24), 0);
    r.write(reg::CFGR, 3, !0);
    assert_eq!(r.read(reg::CFGR) & 3, 2);
}

#[test]
fn cir_enable_readback_and_clear_strobes() {
    let mut r = Rcc::new(None);
    r.write(reg::CIR, 0x003f_3f3f, !0);
    assert_eq!(r.read(reg::CIR), 0x3f00);
    assert_eq!(r.read(0x18), 0);
    r.write(0x18, !0, !0);
    assert_eq!(r.read(0x18), 0);
}

#[test]
fn oscillator_ready_follows_present_sources_without_latency() {
    let mut r = Rcc::new(None);
    r.write(reg::PLLI2SCFGR, 8 | (100 << 6) | (2 << 28), !0);
    r.write(reg::CR, 0x0501_0083, !0);
    assert_eq!(r.read(reg::CR) & (1 << 17), 0);
    assert_ne!(r.read(reg::CR) & (1 << 25), 0);
    assert_ne!(r.read(reg::CR) & (1 << 27), 0);
    r.write(reg::CR, 0x83, !0);
    r.write(reg::PLLCFGR, r.read(reg::PLLCFGR) | (1 << 22), !0);
    r.write(reg::CR, 0x0501_0083, !0);
    assert_eq!(r.read(reg::CR) & ((1 << 25) | (1 << 27)), 0);
    let mut with_lse = Rcc::new(None);
    with_lse.write(reg::BDCR, 1, !0);
    assert_ne!(with_lse.read(reg::BDCR) & 2, 0);
}

#[test]
fn invalid_plli2s_does_not_lock() {
    let mut r = Rcc::new(None);
    assert!(r.plli2s_config_error().is_some());
    r.write(reg::CR, bit::CR_HSION | bit::CR_PLLI2SON, !0);
    assert_eq!(r.read(reg::CR) & bit::CR_PLLI2SRDY, 0);
    r.write(reg::CR, bit::CR_HSION, !0);
    r.write(reg::PLLI2SCFGR, 8 | (100 << 6) | (2 << 28), !0);
    r.write(reg::CR, bit::CR_HSION | bit::CR_PLLI2SON, !0);
    assert_eq!(r.plli2s_config_error(), None);
    assert_ne!(r.read(reg::CR) & bit::CR_PLLI2SRDY, 0);
}

#[test]
fn spi4_spi5_fields_missing_from_svd_are_writable() {
    use essiun_stm32f411::rcc::bit;

    let mut rcc = Rcc::new(None);
    for (offset, field) in [
        (reg::APB2RSTR, bit::APB2RSTR_SPI4RST),
        (reg::APB2RSTR, bit::APB2RSTR_SPI5RST),
        (reg::APB2ENR, bit::APB2ENR_SPI5EN),
        (reg::APB2LPENR, bit::APB2LPENR_SPI5LPEN),
    ] {
        assert_ne!(Rcc::writable_mask(offset) & field, 0);
        rcc.write(offset, field, !0);
        assert_ne!(rcc.read(offset) & field, 0);
        rcc.write(offset, 0, !0);
        assert_eq!(rcc.read(offset) & field, 0);
    }
}

#[test]
fn rm_reset_values_and_special_fields() {
    let mut r = Rcc::new(None);
    for (offset, expected) in [
        (reg::AHB1LPENR, 0x0061_900f),
        (reg::AHB2LPENR, 0x80),
        (reg::APB1LPENR, 0x10e2_c80f),
        (reg::APB2LPENR, 0x0007_7930),
        (reg::PLLI2SCFGR, 0x2400_3000),
    ] {
        assert_eq!(r.read(offset), expected, "{offset:#x}");
    }
    r.write(reg::PLLI2SCFGR, 0x7000_7fff, !0);
    assert_eq!(r.read(reg::PLLI2SCFGR), 0x7400_7fff);
    r.write(reg::CR, bit::CR_HSION | bit::CR_PLLI2SON, !0);
    r.write(reg::PLLI2SCFGR, 0, !0);
    assert_eq!(r.read(reg::PLLI2SCFGR), 0x7400_7fff);
    r.write(reg::DCKCFGR, !0, !0);
    assert_eq!(r.read(reg::DCKCFGR), 1 << 24);
    r.write(reg::BDCR, 1 << 3, !0);
    assert_eq!(r.read(reg::BDCR) & (1 << 3), 1 << 3);
}

#[test]
fn invalid_plls_do_not_lock_or_supply_sysclk() {
    let mut r = Rcc::new(None);
    r.write(reg::PLLCFGR, 0, !0);
    r.write(reg::CR, bit::CR_HSION | bit::CR_PLLON, !0);
    r.write(reg::CFGR, 2, !0);
    assert_eq!(r.read(reg::CR) & bit::CR_PLLRDY, 0);
    assert_eq!(r.read(reg::CFGR) & 0xc, 0);
    assert_eq!(r.clocks().sysclk_hz, 16_000_000);
    assert!(r.pll_config_error().is_some());
    r.write(reg::CR, bit::CR_HSION, !0);
    r.write(reg::PLLCFGR, 2 | (432 << 6), !0);
    r.write(reg::CR, bit::CR_HSION | bit::CR_PLLON, !0);
    assert_eq!(r.read(reg::CR) & bit::CR_PLLRDY, 0);
    r.write(reg::CR, bit::CR_HSION, !0);
    r.write(reg::PLLCFGR, 8 | (100 << 6), !0);
    r.write(reg::CR, bit::CR_HSION | bit::CR_PLLON, !0);
    r.write(reg::CFGR, 2, !0);
    assert_ne!(r.read(reg::CR) & bit::CR_PLLRDY, 0);
    assert_eq!(r.clocks().sysclk_hz, 100_000_000);
    assert_eq!(r.pll_config_error(), None);
}
