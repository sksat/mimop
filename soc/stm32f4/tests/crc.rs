use mimop::bus::BusAccessor;
use mimop_stm32f4::bus::Stm32f411Bus;

#[test]
fn crc_clock_and_reset() {
    let mut bus = Stm32f411Bus::new(None);
    let dr = 0x4002_3000;
    let rcc = 0x40023800;
    let clock = 1 << 12;
    assert_eq!(bus.read32(&(), dr).unwrap(), 0);
    bus.write32(&(), rcc + 48, clock).unwrap();
    bus.write32(&(), dr, 0x1234_5678).unwrap();
    assert_eq!(bus.read32(&(), dr).unwrap(), 0xdf8a_8a2b);
    bus.write32(&(), rcc + 16, clock).unwrap();
    bus.write32(&(), rcc + 16, 0).unwrap();
    assert_eq!(bus.read32(&(), dr).unwrap(), u32::MAX);
}
