use essiun_core::state::{RestoreState, StateMeta, decode_state, encode_state};
use essiun_peripheral_ip::{
    i2c_device::{I2cDeviceModel, I2cPort, I2cRoute},
    spi_device::{SpiDeviceModel, SpiLinks, SpiPort, SpiRoute},
};

#[test]
fn resume_without_gpio_refresh() {
    let mut spi = SpiPort::default();
    let route = SpiRoute {
        sck: 5,
        mosi: None,
        miso: Some(6),
    };
    spi.attach_routed(SpiDeviceModel::Loopback, Some(7), route);
    spi.refresh_links(|_| SpiLinks::ALL);
    spi.set_cs_level(7, false);

    let mut i2c = I2cPort::default();
    i2c.attach_routed(
        I2cDeviceModel::register_file(8),
        I2cRoute { scl: 8, sda: 9 },
    );
    i2c.refresh_links(|_| true);
    assert!(i2c.address(8, false));
    assert!(i2c.write(1));

    let meta = StateMeta {
        id: "ports",
        variant: &[],
        schema_version: 1,
        firmware_fingerprint: None,
    };
    let bytes = encode_state(meta, &(spi, i2c)).unwrap();
    let (_, (mut spi, mut i2c)) = decode_state::<(SpiPort, I2cPort)>(&bytes, "ports", 1).unwrap();
    spi.validate_restored().unwrap();
    i2c.validate_restored().unwrap();
    assert!(spi.has_routes() && i2c.has_routes());
    assert_eq!(spi.devices()[0].route, Some(route));
    spi.idle_miso = 0;
    assert_eq!(spi.exchange(12, 8), 255);
    spi.set_cs_level(7, true);
    assert_eq!(spi.exchange(12, 8), 0);
    assert!(i2c.write(42));
    i2c.start();
    assert!(i2c.address(8, false));
    assert!(i2c.write(1));
    i2c.start();
    assert!(i2c.address(8, true));
    assert_eq!(i2c.read(), 42);
}
