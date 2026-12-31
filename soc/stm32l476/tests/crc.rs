use mimop::bus::BusAccessor;
use mimop_stm32l476::bus::Stm32l476Bus;

#[test]
fn crc_clock_and_reset() {
    let mut bus = Stm32l476Bus::new(true);
    let dr = 0x4002_3000;
    let rcc = 0x40021000;
    let clock = 1 << 12;
    assert_eq!(bus.read32(&(), dr).unwrap(), 0);
    bus.write32(&(), rcc + 72, clock).unwrap();
    bus.write32(&(), dr, 0x1234_5678).unwrap();
    assert_eq!(bus.read32(&(), dr).unwrap(), 0xdf8a_8a2b);
    bus.write32(&(), rcc + 40, clock).unwrap();
    bus.write32(&(), rcc + 40, 0).unwrap();
    assert_eq!(bus.read32(&(), dr).unwrap(), u32::MAX);
}
