use essiun_core::bus::BusAccessor;
use essiun_stm32g071::{gpio::PortId, system::Stm32g071System};

#[test]
fn exti_rising_falling_and_w1c() {
    let mut s = Stm32g071System::new(None);
    let b = s.bus_mut();
    b.gpio[PortId::A.index()].write(0, 0xebff_fffc, u32::MAX);
    b.write32(&(), 0x4002_1800, 1).unwrap();
    b.write32(&(), 0x4002_1804, 1).unwrap();
    b.write32(&(), 0x4002_1880, 1).unwrap();
    b.set_external(PortId::A, 0, Some(false));
    b.sample_exti_edges();
    b.set_external(PortId::A, 0, Some(true));
    b.sample_exti_edges();
    assert_eq!(b.peek(0x4002_180c, 4), Some(1));
    assert_eq!(b.exti_irq_lines(), [true, false, false]);
    b.write32(&(), 0x4002_180c, 1).unwrap();
    assert_eq!(b.peek(0x4002_180c, 4), Some(0));
    b.set_external(PortId::A, 0, Some(false));
    b.sample_exti_edges();
    assert_eq!(b.peek(0x4002_1810, 4), Some(1));
}

#[test]
fn exti_port_selection_and_software_event() {
    let mut s = Stm32g071System::new(None);
    let b = s.bus_mut();
    b.gpio[PortId::A.index()].write(0, 0xebff_ff3f, u32::MAX);
    b.gpio[PortId::B.index()].write(0, 0xffff_ff3f, u32::MAX);
    b.write32(&(), 0x4002_1800, 1 << 3).unwrap();
    b.write32(&(), 0x4002_1860, 1 << 24).unwrap();
    b.write32(&(), 0x4002_1880, 1 << 3).unwrap();
    b.set_external(PortId::A, 3, Some(true));
    b.sample_exti_edges();
    assert_eq!(b.peek(0x4002_180c, 4), Some(0));
    b.set_external(PortId::B, 3, Some(true));
    b.sample_exti_edges();
    assert_eq!(b.peek(0x4002_180c, 4), Some(1 << 3));
    b.write32(&(), 0x4002_180c, 1 << 3).unwrap();
    b.write32(&(), 0x4002_1808, 1 << 3).unwrap();
    assert_eq!(b.peek(0x4002_180c, 4), Some(1 << 3));
}

#[test]
fn swier_is_self_clearing_and_retriggers_without_rtsr() {
    let mut s = Stm32g071System::new(None);
    let b = s.bus_mut();
    let swier = 0x4002_1808;
    let rpr = 0x4002_180c;
    b.write32(&(), swier, 1 << 2).unwrap();
    assert_eq!(b.peek(swier, 4), Some(0));
    assert_eq!(b.peek(rpr, 4), Some(1 << 2));
    b.write32(&(), swier, 1 << 2).unwrap();
    assert_eq!(b.peek(rpr, 4), Some(1 << 2));
    b.write32(&(), rpr, 1 << 2).unwrap();
    b.write32(&(), swier, 1 << 2).unwrap();
    assert_eq!(b.peek(rpr, 4), Some(1 << 2));
}

#[test]
fn exti_event_wakes_wfe_without_irq_mask() {
    use essiun_core::time::Tick;
    let mut s = Stm32g071System::new(None);
    let mut image = vec![0xff; 0x100];
    image[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x46].copy_from_slice(&[0x20, 0xbf, 0x09, 0x20, 0xfe, 0xe7]);
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    s.bus_mut().gpio[0].write(0, 0xebff_fffc, u32::MAX);
    s.bus_mut().write32(&(), 0x4002_1800, 1).unwrap();
    s.bus_mut().write32(&(), 0x4002_1884, 1).unwrap();
    s.step_one();
    s.bus_mut().set_external(PortId::A, 0, Some(true));
    s.run_until(Tick(4));
    assert_eq!(s.cpu().r[0], 9);
    assert_eq!(s.scs().nvic.pending() & (1 << 5), 0);
}
