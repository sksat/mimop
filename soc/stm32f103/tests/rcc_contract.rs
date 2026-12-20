use essiun_core::{board::OpLimitPolicy, bus::BusAccessor};
use essiun_stm32f103::system::Stm32f103System;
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
        (1 << 16, Some(8000000), 128000000),
        (1 << 16, None, 8000000),
    ] {
        let mut r = Rcc::new(hse);
        r.write(CFGR, src | 15 << 18 | 2, !0);
        r.write(CR, CR_HSEON | CR_PLLON | 1, !0);
        assert_eq!(r.clocks().sysclk_hz, hz);
        assert_eq!(r.read(CR) & CR_PLLRDY != 0, hz != 8000000);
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
fn overclocked_pll_locks_and_reports_output_before_switch() {
    // RM0008 §7.2: lock above 72 MHz is emulator policy only.
    let mut b = Stm32f103Bus::new(Some(8_000_000));
    b.write32(&(), RCC_BASE + CFGR, 1 << 16 | 8 << 18).unwrap();
    b.write32(&(), RCC_BASE, CR_HSEON | CR_PLLON | 1).unwrap();
    assert_eq!(b.rcc().clocks().sysclk_hz, 8_000_000);
    assert_eq!(
        b.take_op_limits(),
        [(
            "RCC: PLL output exceeds 72 MHz".into(),
            "PLL output 80000000 Hz, limit 72000000 Hz".into()
        )]
    );
    assert_ne!(b.rcc().read(CR) & CR_PLLRDY, 0);
    b.write32(&(), RCC_BASE + CFGR, 2).unwrap();
    assert_eq!(b.rcc().clocks().sysclk_hz, 80_000_000);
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

// RM0008 §7.2 / §7.3.2: Zephyr switches SW before setting PPRE1.
#[test]
fn zephyr_blue_pill_apb1_transition() {
    let kinds = ["RCC: PCLK1 exceeds 36 MHz"];
    for policy in [OpLimitPolicy::Warn, OpLimitPolicy::Strict] {
        let mut s = blue_pill(policy);
        for (addr, value) in [
            (FLASH_INTERFACE_BASE, 2),
            (RCC_BASE, CR_HSEON | 1),
            (RCC_BASE + CFGR, PLL),
            (RCC_BASE, CR_HSEON | CR_PLLON | 1),
            (RCC_BASE + CFGR, PLL | 2),
        ] {
            s.cpu_write32(addr, value).unwrap();
            if !s.step_one() {
                break;
            }
        }
        if policy == OpLimitPolicy::Strict {
            assert!(
                s.halt_reason()
                    .unwrap()
                    .starts_with(&format!("unsupported: {} at PC", kinds[0]))
            );
            continue;
        }
        assert!(s.step_one(), "{:?}", s.halt_reason());
        assert_eq!(s.bus().rcc().clocks().pclk1_hz, 72_000_000);
        s.cpu_write32(RCC_BASE + CFGR, PLL | 2 | 4 << 8).unwrap();
        assert!(s.step_one());
        let c = s.bus().rcc().clocks();
        assert_eq!((c.sysclk_hz, c.pclk1_hz), (72_000_000, 36_000_000));
        let warnings = s.op_limit_warnings();
        assert_eq!(warnings.len(), kinds.len(), "{warnings:?}");
        for (warning, kind) in warnings.iter().zip(kinds) {
            assert!(
                warning.starts_with(&format!("operating condition: {kind} (")),
                "{warning}"
            );
        }
    }
}

fn blue_pill(policy: OpLimitPolicy) -> Stm32f103System {
    let mut s = Stm32f103System::new(Some(8_000_000));
    s.bus_mut().load_flash(0, &0x2000_5000u32.to_le_bytes());
    s.bus_mut().load_flash(4, &0x0800_0041u32.to_le_bytes());
    s.bus_mut().load_flash(0x40, &0xe7feu16.to_le_bytes());
    s.reset().unwrap();
    s.set_op_limit_policy(policy);
    s
}

// RM0008 §7.2 / §7.3.2: a pending SW request takes effect on PLLRDY.
#[test]
fn overclocked_pll_switches_before_strict_halt() {
    for policy in [OpLimitPolicy::Warn, OpLimitPolicy::Strict] {
        let mut s = blue_pill(policy);
        s.cpu_write32(RCC_BASE + CFGR, 1 << 16 | 8 << 18 | 5 << 8 | 2)
            .unwrap();
        s.cpu_write32(RCC_BASE, CR_HSEON | CR_PLLON | 1).unwrap();
        assert_eq!(s.step_one(), policy == OpLimitPolicy::Warn);
        assert_eq!(s.bus().rcc().clocks().sysclk_hz, 80_000_000);
        let kind = "RCC: PLL output exceeds 72 MHz";
        if policy == OpLimitPolicy::Strict {
            assert!(s.halt_reason().unwrap().contains(kind));
        } else {
            assert!(s.op_limit_warnings()[0].contains(kind));
        }
    }
}
