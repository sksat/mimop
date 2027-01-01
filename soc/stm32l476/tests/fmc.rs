use mimop::bus::BusAccessor;
use mimop_stm32l476::system::Stm32l476System as System;

// RM0351 §§16.6–16.7. RCC AHB3 gate and reset.
#[test]
fn memory_controller_registers() {
    let mut s = System::new(true);
    let b = s.bus_mut();
    let f = 0xa0000000;
    let en = 0x40021050;
    assert_eq!(b.read32(&(), f), Ok(0));
    b.write32(&(), en, 1).unwrap();
    assert_eq!(b.read32(&(), f), Ok(0x30db));
    assert_eq!(b.read32(&(), f + 0x80), Ok(0x18));
    assert_eq!(b.read32(&(), f + 0x84), Ok(0x40));
    assert!(b.read32(&(), f + 0x140).is_err());
    b.write32(&(), f + 4, 0x123456).unwrap();
    assert_eq!(b.read32(&(), f + 4), Ok(0x123456));
    b.write32(&(), en - 32, 1).unwrap();
    assert_eq!(b.read32(&(), f), Ok(0));
    b.write32(&(), en - 32, 0).unwrap();
    assert_eq!(b.read32(&(), f + 4), Ok(0xfffffff));
    assert!(b.read32(&(), 0x60000000).is_err());
}
