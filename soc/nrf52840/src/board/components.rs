use super::*;
use mimop::{
    bus_component::BusSignal,
    components::{i2c_target::*, spi_target::*},
};
impl<W: Wiring> PinWiring for Board<W> {
    type Pad = u8;
    fn wired(&self) -> &[(BusComponentSpec, u8)] {
        &self.system.bus.wired
    }
    fn wired_mut(&mut self) -> &mut Vec<(BusComponentSpec, u8)> {
        &mut self.system.bus.wired
    }
    fn instances(&self, spi: bool) -> Vec<u8> {
        (1..=if spi { 4 } else { 2 }).collect()
    }
    fn pad(&self, name: &str) -> Option<(u8, String)> {
        let p = self.pin_by_name(name)?;
        Some((p, self.pin_label(p)))
    }
    fn pad_key(p: u8) -> u16 {
        p.into()
    }
    fn route_label(&self, _: u8, _: BusSignal, _: u8) -> Option<String> {
        Some("PSEL".into())
    }
    fn route_error(&self, p: u8, s: BusSignal, id: u8) -> Option<String> {
        use BusSignal::*;
        let m = &self.system.bus.master[id as usize - 1];
        let connected = match s {
            Sck | Mosi | Miso => {
                matches!(m.mode, 1 | 7)
                    && m.pins[match s {
                        Sck => 0,
                        Mosi => 1,
                        _ => 2,
                    }] == p as u32
            }
            Scl | Sda => matches!(m.mode, 5 | 6) && m.pins[usize::from(s == Sda)] == p as u32,
            _ => self.system.bus.outputs().0 & (1 << p) != 0,
        };
        (!connected).then(|| "pin not driven or controller PSEL mismatch".into())
    }
    fn wired_spi_port(&self, id: u8) -> &SpiPort {
        &self.system.bus.master[id as usize - 1].spi
    }
    fn wired_i2c_port(&self, id: u8) -> &I2cPort {
        &self.system.bus.master[id as usize - 1].i2c
    }
    fn attach_spi_routed(
        &mut self,
        id: u8,
        model: SpiComponent,
        cs: Option<u8>,
        sck: u8,
        mosi: Option<u8>,
        miso: Option<u8>,
    ) {
        let m = &mut self.system.bus.master[id as usize - 1];
        m.spi.attach_routed(
            model,
            cs.map(u16::from),
            SpiRoute {
                sck: sck.into(),
                mosi: mosi.map(u16::from),
                miso: miso.map(u16::from),
            },
        );
        m.links();
        m.pads(self.system.bus.pads)
    }
    fn attach_i2c_routed(&mut self, id: u8, model: I2cComponent, scl: u8, sda: u8) {
        let m = &mut self.system.bus.master[id as usize - 1];
        m.i2c.attach_routed(
            model,
            I2cRoute {
                scl: scl.into(),
                sda: sda.into(),
            },
        );
        m.links()
    }
}
