use super::*;
use mimop_core::bus_component::BusSignal;
use mimop_stm32f103::gpio::{Pad, pad_key};

impl PinWiring for BluePillSystem {
    type Pad = Pad;

    fn wired(&self) -> &[(BusComponentSpec, u8)] {
        &self.components
    }

    fn wired_mut(&mut self) -> &mut Vec<(BusComponentSpec, u8)> {
        &mut self.components
    }

    fn instances(&self, spi: bool) -> Vec<u8> {
        if spi {
            SpiId::ALL.iter().map(|id| id.index() as u8 + 1).collect()
        } else {
            I2cId::ALL.iter().map(|id| id.index() as u8 + 1).collect()
        }
    }

    fn pad(&self, name: &str) -> Option<(Pad, String)> {
        let n = self.pin_by_name(name)?;
        let pad = (PORTS[usize::from(n / 16)], usize::from(n % 16));
        Some((pad, format!("P{:?}{}", pad.0, pad.1)))
    }

    fn route_error(&self, pad: Pad, signal: BusSignal, id: u8) -> Option<String> {
        self.soc()
            .bus()
            .bus_route_error(Self::pad_key(pad), signal, id)
    }
    fn route_label(&self, (port, pin): Pad, signal: BusSignal, n: u8) -> Option<String> {
        mimop_stm32f103::af::bus_remap(port, pin, signal, n).map(|bit| format!("remap {bit}"))
    }

    fn exclusive_routes(&self) -> bool {
        true
    }

    fn pad_key(pad: Pad) -> u16 {
        pad_key(pad)
    }

    fn wired_spi_port(&self, id: u8) -> &SpiPort {
        self.spi_port(SpiId::ALL[usize::from(id - 1)])
    }

    fn wired_i2c_port(&self, id: u8) -> &I2cPort {
        self.i2c_port(I2cId::ALL[usize::from(id - 1)])
    }

    fn attach_spi_routed(
        &mut self,
        id: u8,
        model: SpiComponent,
        cs: Option<Pad>,
        sck: Pad,
        mosi: Option<Pad>,
        miso: Option<Pad>,
    ) {
        self.system.attach_spi_component_routed(
            SpiId::ALL[usize::from(id - 1)],
            model,
            cs,
            (sck, mosi, miso),
        );
    }

    fn attach_i2c_routed(&mut self, id: u8, model: I2cComponent, scl: Pad, sda: Pad) {
        self.system
            .attach_i2c_component_routed(I2cId::ALL[usize::from(id - 1)], model, (scl, sda));
    }
}
