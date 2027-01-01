mod common;

use mimop::{
    bus::{BusAccessor, BusError},
    lenient_mmio::{LenientBus, LenientMmio},
};
use mimop_stm32f103::{
    bus::Stm32f103Bus, lenient_policy::Stm32Policy, lenient_reset_values::RESET_VALUES,
};

#[test]
fn only_device_slaves_get_plain_registers() {
    let mut b = Stm32f103Bus::new(None);
    let address = 0x40006400;
    assert_eq!(b.read32(&(), address), Ok(0));
    let mut store = LenientMmio::with_reset_values(RESET_VALUES);
    let mut bus = LenientBus::new(b, &mut store, 0, 0, Stm32Policy::new());
    bus.write32(&(), 0x4002101c, 1 << 25).unwrap();
    assert_eq!(bus.read32(&(), address), Ok(0x10002));
    assert!(bus.store.warnings().is_empty());
    assert_eq!(bus.read32(&(), 0x40002c00).unwrap(), 0);
    assert_eq!(bus.read32(&(), 0x1ffff800), Ok(0x00ff5aa5));
    for address in [0x40000c00, 0x1ffff000, 0x08010000] {
        assert_eq!(
            bus.read32(&(), address),
            Err(BusError::Unmapped { address })
        );
    }
}

#[test]
fn firmware_can_access() {
    use mimop::board::MmioPolicy;
    let mut s = common::program(&[0x6008, 0x680a]);
    s.cpu_mut().r[1] = 0x40006400;
    s.cpu_mut().r[0] = 42;
    let mut lenient = s.fork().unwrap();
    lenient.set_mmio_policy(MmioPolicy::Lenient);
    for system in [&mut s, &mut lenient] {
        assert!(system.step_one() && system.step_one());
        assert_eq!(system.cpu().r[2], 0);
        assert!(system.lenient_mmio_warnings().is_empty());
    }
}

#[test]
fn pwr_uses_hardware_masks_even_when_lenient() {
    let mut store = LenientMmio::with_reset_values(RESET_VALUES);
    let mut bus = LenientBus::new(
        Stm32f103Bus::new(None),
        &mut store,
        0,
        0,
        Stm32Policy::new(),
    );
    bus.write32(&(), 0x4002_101c, 1 << 28).unwrap();
    bus.write32(&(), 0x4000_7000, !0).unwrap();
    assert_eq!(bus.read32(&(), 0x4000_7000), Ok(0x1f3));
    assert!(bus.store.warnings().is_empty());
}
