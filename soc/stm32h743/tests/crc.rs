use mimop::bus::BusAccessor;
use mimop_stm32h743::bus::Stm32h743Bus;

#[test]
fn crc_clock_and_reset() {
    let mut bus = Stm32h743Bus::new(None, false);
    let dr = 0x5802_4c00;
    let rcc = 0x58024400;
    let clock = 1 << 19;
    assert_eq!(bus.read32(&(), dr).unwrap(), 0);
    bus.write32(&(), rcc + 224, clock).unwrap();
    bus.write32(&(), dr, 0x1234_5678).unwrap();
    assert_eq!(bus.read32(&(), dr).unwrap(), 0xdf8a_8a2b);
    bus.write32(&(), rcc + 136, clock).unwrap();
    bus.write32(&(), rcc + 136, 0).unwrap();
    assert_eq!(bus.read32(&(), dr).unwrap(), u32::MAX);
}
