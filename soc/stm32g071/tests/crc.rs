use mimop::bus::BusAccessor;
use mimop_stm32g071::bus::Stm32g071Bus;

#[test]
fn crc_clock_and_reset() {
    let mut bus = Stm32g071Bus::new(None);
    let dr = 0x4002_3000;
    let rcc = 0x40021000;
    let clock = 1 << 12;
    assert_eq!(bus.read32(&(), dr).unwrap(), 0);
    bus.write32(&(), rcc + 56, clock).unwrap();
    bus.write32(&(), dr, 0x1234_5678).unwrap();
    assert_eq!(bus.read32(&(), dr).unwrap(), 0xdf8a_8a2b);
    bus.write32(&(), rcc + 40, clock).unwrap();
    bus.write32(&(), rcc + 40, 0).unwrap();
    assert_eq!(bus.read32(&(), dr).unwrap(), u32::MAX);
}

#[test]
fn resume_crc32_between_word_and_halfword_feeds() {
    use mimop::state::SaveState;
    use mimop_stm32g071::system::Stm32g071System;

    let dr = 0x4002_3000;
    let mut original = Stm32g071System::new(None);
    original.cpu_write32(0x4002_1038, 1 << 12).unwrap();
    original.cpu_write32(dr + 8, 0xa1).unwrap();
    original.cpu_write32(dr, 0x3132_3334).unwrap();
    let mut restored = Stm32g071System::new(None);
    restored
        .restore_state(&original.save_state().unwrap())
        .unwrap();
    for system in [&mut original, &mut restored] {
        let bus = system.bus_mut();
        bus.write16(&(), dr, 0x3536).unwrap();
        bus.write16(&(), dr, 0x3738).unwrap();
        bus.write8(&(), dr, b'9').unwrap();
        assert_eq!(!bus.read32(&(), dr).unwrap(), 0xcbf4_3926);
    }
}
