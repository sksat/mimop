//! RM0390 §30, RCC APB1 clock and reset registers.
use mimop::bus::BusAccessor;
use mimop_stm32f4::f446::Stm32f446Bus as Bus;
#[test]
fn gated_loopback() {
    let mut bus = Bus::new(None);
    let en = 0x40023840;
    let rst = 0x40023820;
    let master = 0x40006400;
    let can = 0x40006800;
    assert_eq!(bus.read32(&(), can), Ok(0));
    let mask = 3 << 25;
    bus.write32(&(), en, mask).unwrap();
    assert_eq!(bus.read32(&(), can), Ok(0x10002));
    for (a, v) in [
        (master + 0x21c, 16384),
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

// RM0390 §§30.7.4, 30.8. CAN2 can only match the upper partition,
// even if CAN1 has a matching bank with higher priority.
#[test]
fn slave_vectors_and_partition() {
    use mimop_stm32f4::f446::Stm32f446System;
    let mut s = Stm32f446System::new(None);
    let mut flash = [0xff; 0x100];
    flash[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    flash[0x40..0x42].copy_from_slice(&0xe7feu16.to_le_bytes());
    s.bus_mut().load_flash(0, &flash);
    s.reset().unwrap();
    let master = 0x4000_6400;
    let slave = 0x4000_6800;
    for (a, v) in [
        (0x4002_3840, 3 << 25),
        (master + 0x20c, 1),
        (master + 0x214, 1 << 7),
        (master + 0x21c, 1 | 1 << 7),
        (master + 0x200, 7 << 8),
        (slave, 1),
        (slave + 28, 0xc0000000),
        (slave + 20, 0x13),
        (slave, 0),
        (slave + 0x180, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(mimop::Tick(500));
    assert_eq!(s.cpu_read32(slave + 12), Ok(0));
    assert_eq!(s.cpu_read32(slave + 16), Ok(1));
    assert_eq!(s.cpu_read32(0xe000_e200).unwrap() >> 19 & 15, 0);
    assert_eq!(s.cpu_read32(0xe000_e204).unwrap() >> 31, 1);
    assert_eq!(s.cpu_read32(0xe000_e208).unwrap() & 7, 2);
}
