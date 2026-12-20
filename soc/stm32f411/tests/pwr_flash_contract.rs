use essiun_core::bus::BusAccessor;
use essiun_stm32f411::{bus::Stm32f411Bus, pwr::Pwr};

const RCC_CR: u32 = 0x4002_3800;
const RCC_PLLCFGR: u32 = 0x4002_3804;
const RCC_CFGR: u32 = 0x4002_3808;
const RCC_APB1ENR: u32 = 0x4002_3840;
const FLASH_ACR: u32 = 0x4002_3c00;
const PWR_CR: u32 = 0x4000_7000;

#[test]
fn pwr_reset_fields_and_pll_dependent_vos() {
    let mut p = Pwr::new();
    assert_eq!(p.read(0, false), 0x8000);
    assert_eq!(p.read(4, false) & (1 << 14), 0);
    p.write(0, 0x0030_0c0c | 0x4000, !0, false);
    assert_eq!(p.read(0, false) & 0x0030_0c0c, 0x0030_0c00);
    assert_eq!(p.read(0, false) & 0xc000, 0x4000);
    p.write(0, 0xc000 | 0x0030_0c00, !0, true);
    assert_eq!(p.read(0, true) & 0xc000, 0x4000);
    assert_ne!(p.read(4, true) & (1 << 14), 0);
}

fn bus() -> Stm32f411Bus {
    let mut bus = Stm32f411Bus::new(None);
    bus.write32(&(), RCC_APB1ENR, 1 << 28).unwrap();
    bus
}

fn set_pll_48(bus: &mut Stm32f411Bus) {
    // HSI 16 MHz / M=8 * N=96 / P=4.
    bus.write32(&(), RCC_PLLCFGR, 8 | (96 << 6) | (1 << 16))
        .unwrap();
    bus.write32(&(), RCC_CR, 1 | (1 << 24)).unwrap();
}

#[test]
fn flash_latency_checked_on_clock_switch_and_correct_order_passes() {
    let mut bad = bus();
    set_pll_48(&mut bad);
    bad.write32(&(), RCC_CFGR, 2).unwrap();
    assert_eq!(
        bad.take_op_limits()[0].0,
        "FLASH latency below HCLK requirement"
    );

    let mut good = bus();
    good.write32(&(), FLASH_ACR, 1).unwrap();
    set_pll_48(&mut good);
    good.write32(&(), RCC_CFGR, 2).unwrap();
    assert_eq!(good.take_unsupported(), None);
}

#[test]
fn scale_three_rejects_84_mhz_pll() {
    let mut bus = bus();
    bus.write32(&(), PWR_CR, 0x4000).unwrap();
    bus.write32(&(), FLASH_ACR, 2).unwrap();
    bus.write32(&(), RCC_PLLCFGR, 16 | (168 << 6)).unwrap();
    bus.write32(&(), RCC_CR, 1 | (1 << 24)).unwrap();
    bus.write32(&(), RCC_CFGR, 2).unwrap();
    assert_eq!(
        bus.take_op_limits()[0].0,
        "HCLK exceeds voltage scale limit"
    );
}

// RM0383 §5.4.1 / §3.4 and DS10314 voltage scaling table: reset scale 2 caps HCLK at 84 MHz.
// ST LL uses two wait states above 64 MHz at scale 2 (stm32f411xe.h).
#[test]
fn zephyr_nucleo_f411re_reset_vos() {
    use essiun_core::board::OpLimitPolicy;
    use essiun_stm32f411::system::Stm32f411System;
    let kinds = [
        "FLASH latency below HCLK requirement",
        "HCLK exceeds voltage scale limit",
    ];
    for policy in [OpLimitPolicy::Warn, OpLimitPolicy::Strict] {
        let mut s = Stm32f411System::new(Some(8_000_000));
        s.bus_mut().load_flash(0, &0x2000_5000u32.to_le_bytes());
        s.bus_mut().load_flash(4, &0x0800_0041u32.to_le_bytes());
        s.bus_mut().load_flash(0x40, &0xe7feu16.to_le_bytes());
        s.reset().unwrap();
        s.set_op_limit_policy(policy);
        for (addr, value) in [
            (FLASH_ACR, 2),
            (RCC_CR, 0x50001),
            (RCC_PLLCFGR, 8 | 384 << 6 | 1 << 16 | 1 << 22 | 8 << 24),
            (RCC_CR, 0x1050001),
            (RCC_CFGR, 2),
            (RCC_CFGR, 2 | 4 << 10),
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
        assert_eq!(s.bus().pwr().read(0, true) & 0xc000, 0x8000);
        let c = s.bus().rcc().clocks();
        assert_eq!((c.sysclk_hz, c.hclk_hz), (96_000_000, 96_000_000));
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
