use mimop_peripheral_ip::spi_device::{SpiDeviceModel, SpiPort};
use mimop_stm32_common::ip::spi_cs::ChipSelects;

#[test]
fn only_changed_attached_pins_are_published() {
    let mut pins = ChipSelects::default();
    let mut port = SpiPort::default();
    port.attach(SpiDeviceModel::Loopback, None);
    pins.rebuild(&[port.clone()]);
    assert_eq!(pins.ports(), 0);
    port.attach(SpiDeviceModel::Loopback, Some(19));
    port.attach(SpiDeviceModel::Loopback, Some(22));
    port.set_cs_level(22, false);
    pins.rebuild(&[port]);
    assert_eq!(pins.ports(), 2);
    assert_eq!(pins.mask(1), 0x48);
    assert_eq!(pins.changed(1, 8), 0);
    assert_eq!(pins.changed(1, !0), 64);
    assert_eq!(pins.changed(1, 0), 0x48);
    assert_eq!(pins.changed(1, 1), 0);
}
