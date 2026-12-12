use essiun_core::bus::BusAccessor;
use essiun_stm32g071::bus::Stm32g071Bus;

#[test]
fn hsi_divider_pll_switch_and_apb_prescaler() {
    let mut b = Stm32g071Bus::new(None);
    assert_eq!(b.hclk_hz(), 16_000_000);
    assert_eq!(b.pclk_hz(), 16_000_000);
    b.write32(&(), 0x4002_1000, 0x563 | 1 << 11).unwrap();
    assert_eq!(b.hclk_hz(), 8_000_000);
    b.write32(&(), 0x4002_1000, 0x563).unwrap();
    b.write32(&(), 0x4002_2000, 0x602).unwrap();
    b.write32(&(), 0x4002_100c, 0x1000_0801).unwrap();
    b.write32(&(), 0x4002_1000, 0x0100_0563).unwrap();
    assert_ne!(b.read32(&(), 0x4002_1000).unwrap() & (1 << 25), 0);
    b.write32(&(), 0x4002_1008, 2 | 4 << 12).unwrap();
    assert_eq!(b.hclk_hz(), 64_000_000);
    assert_eq!(b.pclk_hz(), 32_000_000);
    assert!(b.halt_reason().is_none());
}

#[test]
fn invalid_pll_and_unsupported_clock_source() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_100c, 0x1000_0101).unwrap();
    b.write32(&(), 0x4002_1000, 0x0100_0563).unwrap();
    assert_eq!(b.read32(&(), 0x4002_1000).unwrap() & (1 << 25), 0);
    b.write32(&(), 0x4002_1054, 1 << 2).unwrap();
    assert!(b.halt_reason().unwrap().contains("CCIPR"));
}

#[test]
fn latency_violation_halts() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_100c, 0x1000_0801).unwrap();
    b.write32(&(), 0x4002_1000, 0x0100_0563).unwrap();
    b.write32(&(), 0x4002_1008, 2).unwrap();
    assert!(b.halt_reason().unwrap().contains("FLASH latency"));
}

#[test]
fn range_two_rejects_hclk_above_sixteen_mhz() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_103c, 1 << 28).unwrap();
    b.write32(&(), 0x4000_7000, 2 << 9).unwrap();
    b.write32(&(), 0x4002_2000, 0x602).unwrap();
    b.write32(&(), 0x4002_100c, 0x1000_0801).unwrap();
    b.write32(&(), 0x4002_1000, 0x0100_0563).unwrap();
    b.write32(&(), 0x4002_1008, 2).unwrap();
    assert!(b.halt_reason().unwrap().contains("VOS range"));
}
