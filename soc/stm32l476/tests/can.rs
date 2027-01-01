//! RM0351 §46, RCC APB1 clock and reset registers.
use mimop::bus::BusAccessor;
use mimop_stm32l476::bus::Stm32l476Bus as Bus;
#[test]
fn gated_loopback() {
    let mut bus = Bus::new(false);
    let en = 0x40021058;
    let rst = 0x40021038;
    let master = 0x40006400;
    let can = 0x40006400;
    assert_eq!(bus.read32(&(), can), Ok(0));
    let mask = 1 << 25;
    bus.write32(&(), en, mask).unwrap();
    assert_eq!(bus.read32(&(), can), Ok(0x10002));
    assert_eq!(bus.read32(&(), can + 0x200), Ok(0x2a1c0e01));
    for (a, v) in [
        (master + 0x21c, 1),
        (master + 0x200, 0xe00),
        (can, 1),
        (can + 28, 0xc0000000),
        (can, 0),
        (can + 0x180, 1),
    ] {
        bus.write32(&(), a, v).unwrap();
    }
    bus.set_now(mimop::Tick(500));
    assert_eq!(bus.read32(&(), can + 8).unwrap() & 15, 3);
    assert_eq!(bus.read32(&(), can + 12), Ok(1));
    bus.write32(&(), rst, mask).unwrap();
    bus.write32(&(), rst, 0).unwrap();
    assert_eq!(bus.read32(&(), can + 12), Ok(0));
}
