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
        bad.take_unsupported(),
        Some("unsupported: FLASH latency below HCLK requirement".into())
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
        bus.take_unsupported(),
        Some("unsupported: HCLK exceeds voltage scale limit".into())
    );
}
