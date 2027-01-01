use mimop::bus::BusAccessor;
use mimop_stm32f4::f446::Stm32f446System as System;

// RM0390 §§11.6–11.8, Tables 42–43. RCC AHB3 gate and reset.
#[test]
fn memory_controller_registers() {
    let mut s = System::new(None);
    let b = s.bus_mut();
    let f = 0xa0000000;
    let en = 0x40023838;
    assert_eq!(b.read32(&(), f), Ok(0));
    b.write32(&(), en, 1).unwrap();
    assert_eq!(b.read32(&(), f), Ok(0x30db));
    assert_eq!(b.read32(&(), f + 0x80), Ok(0x18));
    assert_eq!(b.read32(&(), f + 0x84), Ok(0x40));
    assert_eq!(b.read32(&(), f + 0x140), Ok(0x2d0));
    b.write32(&(), f + 4, 0x123456).unwrap();
    assert_eq!(b.read32(&(), f + 4), Ok(0x123456));
    b.write32(&(), en - 32, 1).unwrap();
    assert_eq!(b.read32(&(), f), Ok(0));
    b.write32(&(), en - 32, 0).unwrap();
    assert_eq!(b.read32(&(), f + 4), Ok(0xfffffff));
    assert!(b.read32(&(), 0x60000000).is_err());
}
