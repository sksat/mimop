use essiun_core::bus::BusAccessor;
use essiun_stm32f103::{
    bus::Stm32f103Bus,
    memory_map::*,
    rcc::{Rcc, bit::*, reg::*},
};
const PLL: u32 = 1 << 16 | 7 << 18;
#[test]
fn sources_and_prescalers() {
    let mut r = Rcc::new(Some(8_000_000));
    assert_eq!(
        (r.read(CR), r.read(AHBENR), r.read(CSR)),
        (0x83, 20, 0xc000000)
    );
    r.write(CSR, CSR_RMVF, !0);
    assert_eq!(r.read(CSR), 0);
    r.write(CFGR, PLL | 2 | 4 << 8, !0);
    assert_eq!(r.read(CFGR) & 12, 0);
    r.write(CR, CR_HSEON | CR_PLLON, !0);
    assert_eq!(r.read(CFGR) & 12, 8);
    r.write(CR, 0, !0);
    assert_eq!(r.read(CR) & 0x3030000, 0x3030000);
    let c = r.clocks();
    assert_eq!(
        (c.sysclk_hz, c.hclk_hz, c.pclk1_hz, c.pclk2_hz),
        (72000000, 72000000, 36000000, 72000000)
    );
    r.write(CFGR, 2 | 8 << 4 | 5 << 11, !0);
    assert_eq!(r.clocks().pclk2_hz, 9000000);
    r.write(CFGR, 1, !0);
    assert_eq!(r.read(CFGR) & 12, 4);
    r.write(CR, 0, !0);
    assert_ne!(r.read(CR) & CR_HSERDY, 0);
}

#[test]
fn pll_lock_limits() {
    for (src, hse, hz) in [
        (0, None, 64000000),
        (3 << 16, Some(8000000), 64000000),
        (1 << 16, Some(8000000), 8000000),
        (1 << 16, None, 8000000),
    ] {
        let mut r = Rcc::new(hse);
        r.write(CFGR, src | 15 << 18 | 2, !0);
        r.write(CR, CR_HSEON | CR_PLLON | 1, !0);
        assert_eq!(r.clocks().sysclk_hz, hz);
        assert_eq!(r.read(CR) & CR_PLLRDY != 0, hz == 64000000);
        assert_eq!(r.read(CR) & CR_HSERDY != 0, hse.is_some());
        if src == 1 << 16 && hse.is_some() {
            assert!(r.pll_config_error().is_some());
        }
    }
}

#[test]
fn apb1_limit() {
    let mut b = Stm32f103Bus::new(Some(8000000));
    for (a, v) in [
        (FLASH_INTERFACE_BASE, 2),
        (RCC_BASE + APB1ENR, 1 << 17),
        (RCC_BASE + CFGR, PLL | 2),
        (RCC_BASE, CR_HSEON | CR_PLLON),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    assert!(
        b.take_op_limits()
            .pop()
            .unwrap()
            .0
            .contains("RCC: PCLK1 exceeds 36 MHz")
    );
}

#[test]
fn gates_and_resets() {
    for (base, bit, enable, reset, initial) in [
        (GPIOA_BASE, 2, APB2ENR, APB2RSTR, 0x44444444),
        (AFIO_BASE, 0, APB2ENR, APB2RSTR, 0),
        (PWR_BASE, 28, APB1ENR, APB1RSTR, 0),
        (USART1_BASE + 8, 14, APB2ENR, APB2RSTR, 0),
        (USART2_BASE + 8, 17, APB1ENR, APB1RSTR, 0),
        (USART3_BASE + 8, 18, APB1ENR, APB1RSTR, 0),
    ] {
        let mut b = Stm32f103Bus::new(None);
        for reg in [enable, reset] {
            b.write32(&(), base, 3).unwrap();
            assert_eq!(b.read32(&(), base).unwrap(), 0);
            b.write32(
                &(),
                RCC_BASE + reg,
                if reg == enable { 1 << bit } else { 0 },
            )
            .unwrap();
            assert_eq!(b.read32(&(), base).unwrap(), initial);
            b.write32(&(), base, 1).unwrap();
            assert_eq!(b.read32(&(), base).unwrap(), 1);
            b.write32(&(), RCC_BASE + reset, 1 << bit).unwrap();
        }
    }
}

#[test]
fn invalid_pll_reports_bus_halt_without_switching() {
    let mut b = Stm32f103Bus::new(Some(8000000));
    b.write32(&(), RCC_BASE + CFGR, 1 << 16 | 8 << 18 | 2)
        .unwrap();
    b.write32(&(), RCC_BASE + CR, CR_HSEON | CR_PLLON).unwrap();
    assert_eq!(b.rcc().clocks().sysclk_hz, 8000000);
    assert!(b.take_op_limits()[0].0.contains("RCC: PLL"));
}

#[test]
fn ready_flags_latch_and_clear_by_lane() {
    let mut r = Rcc::new(Some(8000000));
    r.write(CIR, 0x1f00, !0);
    r.write(CR, CR_HSEON | CR_PLLON | 1, !0);
    assert_eq!(r.read(CIR), 0x1f18);
    r.write(CIR, 8 << 16, 0xff << 16);
    assert_eq!(r.read(CIR), 0x1f10);
}

#[test]
fn lse_ready_tracks_enable_only_with_crystal() {
    for (mut r, ready) in [
        (Rcc::new(None), BDCR_LSERDY),
        (Rcc::new(None).with_lse(false), 0),
    ] {
        r.write(BDCR, BDCR_LSEON, !0);
        assert_eq!(r.read(BDCR), BDCR_LSEON | ready);
        r.write(BDCR, 0, !0);
        assert_eq!(r.read(BDCR), 0);
    }
}
