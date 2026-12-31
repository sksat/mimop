use super::*;
use mimop::{
    bus_component::BusSignal,
    components::{i2c_target::*, spi_target::*},
};

impl<W: Wiring> PinWiring for Board<W> {
    type Pad = u8;
    fn wired(&self) -> &[(BusComponentSpec, u8)] {
        &self.io.wired
    }
    fn wired_mut(&mut self) -> &mut Vec<(BusComponentSpec, u8)> {
        &mut self.io.wired
    }
    fn instances(&self, _: bool) -> Vec<u8> {
        vec![1]
    }
    fn pad(&self, name: &str) -> Option<(u8, String)> {
        let p = self.pin_by_name(name)?;
        Some((p, self.pin_label(p)))
    }
    fn pad_key(p: u8) -> u16 {
        p.into()
    }
    fn exclusive_routes(&self) -> bool {
        true
    }
    fn route_label(&self, p: u8, s: BusSignal, _: u8) -> Option<String> {
        crate::fabric::remap(p, s).map(|r| format!("remap {r}"))
    }
    fn route_error(&self, p: u8, s: BusSignal, _: u8) -> Option<String> {
        (!self.soc.bus.linked(p, s))
            .then(|| "check AFIO remap, peripheral clock and GPIO mode".into())
    }
    fn wired_spi_port(&self, _: u8) -> &SpiPort {
        &self.soc.bus.buses.spi
    }
    fn wired_i2c_port(&self, _: u8) -> &I2cPort {
        &self.soc.bus.buses.i2c.port
    }
    fn attach_spi_routed(
        &mut self,
        _: u8,
        model: SpiComponent,
        cs: Option<u8>,
        sck: u8,
        mosi: Option<u8>,
        miso: Option<u8>,
    ) {
        self.soc.spi1().attach_routed(
            model,
            cs.map(u16::from),
            SpiRoute {
                sck: sck.into(),
                mosi: mosi.map(u16::from),
                miso: miso.map(u16::from),
            },
        );
        self.soc.bus.links();
    }
    fn attach_i2c_routed(&mut self, _: u8, model: I2cComponent, scl: u8, sda: u8) {
        self.soc.i2c1().attach_routed(
            model,
            I2cRoute {
                scl: scl.into(),
                sda: sda.into(),
            },
        );
        self.soc.bus.links();
    }
}
