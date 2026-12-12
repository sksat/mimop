use essiun_core::{
    bus::{BusAccessor, BusError},
    lenient_mmio::{LenientBus, LenientMmio},
};
use essiun_stm32f103::{
    bus::Stm32f103Bus, lenient_policy::Stm32Policy, lenient_reset_values::RESET_VALUES,
};
#[test]
fn only_device_slaves_get_plain_registers() {
    let mut b = Stm32f103Bus::new(None);
    let address = 0x40000000;
    assert_eq!(b.read32(&(), address), Err(BusError::Unmapped { address }));
    let mut store = LenientMmio::with_reset_values(RESET_VALUES);
    let mut bus = LenientBus::new(b, &mut store, 0, 0, Stm32Policy);
    bus.write8(&(), address + 1, 1).unwrap();
    assert_eq!(bus.read32(&(), address).unwrap(), 256);
    assert_eq!(bus.read32(&(), 0x40002c00).unwrap(), 127);
    for address in [0x40000c00, 0x1ffff000, 0x1ffff800, 0x08010000] {
        assert_eq!(
            bus.read32(&(), address),
            Err(BusError::Unmapped { address })
        );
    }
}

#[test]
fn bit_band_and_byte_lanes_share_the_same_word() {
    let mut store = LenientMmio::with_reset_values(RESET_VALUES);
    let mut bus = LenientBus::new(Stm32f103Bus::new(None), &mut store, 0x80, 9, Stm32Policy);
    bus.write32(&(), 0x4200_0000 + 4 * 13, 1).unwrap();
    assert_eq!(bus.read8(&(), 0x4000_0001).unwrap(), 0x20);
    assert_eq!(bus.store.warnings().len(), 1);
}
