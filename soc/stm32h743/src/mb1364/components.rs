use super::*;
use crate::gpio::{Pad, pad_key};
use mimop::bus_component::BusSignal;

impl<M: Model> PinWiring for Mb1364<M> {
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
        let pad = if let Some(n) = self.pin_by_name(name) {
            (PORTS[usize::from(n / 16)], usize::from(n % 16))
        } else {
            // The 64-bit GPIO snapshot stops at PD15. The LQFP144 also bonds PE–PG and PH0/1.
            let rest = name.strip_prefix('P')?;
            let index = rest.as_bytes().first()?.checked_sub(b'A')?;
            let port = *PortId::ALL.get(usize::from(index))?;
            let pin = rest.get(1..)?.parse::<usize>().ok()?;
            if pin >= 16 || Package::Lqfp144.pads(port) & (1 << pin) == 0 {
                return None;
            }
            (port, pin)
        };
        Some((pad, format!("P{:?}{}", pad.0, pad.1)))
    }

    fn route_error(&self, pad: Pad, signal: BusSignal, id: u8) -> Option<String> {
        self.soc()
            .bus()
            .bus_route_error(Self::pad_key(pad), signal, id)
    }
    fn route_label(&self, (port, pin): Pad, signal: BusSignal, n: u8) -> Option<String> {
        crate::af::bus_af(port, pin, signal, n).map(|af| format!("AF{af}"))
    }

    fn pad_key(pad: Pad) -> u16 {
        pad_key(pad)
    }

    fn wired_audio(&self, id: u8) -> Option<&mimop::components::audio::AudioPort> {
        self.soc()
            .bus()
            .attached_audio(SpiId::ALL[usize::from(id - 1)])
    }
    fn attach_audio_routed(&mut self, id: u8, route: Vec<(BusSignal, u16)>) -> Result<(), String> {
        let bus = self.soc_mut().bus_mut();
        let id = SpiId::ALL[usize::from(id - 1)];
        if bus.attached_audio(id).is_some() {
            return Err("audio port is occupied".into());
        }
        bus.audio_port(id)
            .ok_or("controller does not support audio")?
            .set_route(route);
        bus.rebuild_links();
        Ok(())
    }

    fn sai_pad(&self, pad: Pad, signal: BusSignal, id: u8) -> Option<(u32, bool)> {
        mimop_stm32_common::ip::sai::component_pad(
            crate::pin_functions::SAI,
            self.soc().bus().gpio(pad.0),
            Self::pad_key(pad),
            signal,
            id,
        )
    }
    fn wired_sai(&self, id: u8) -> Option<&mimop::components::audio::AudioPort> {
        self.soc().bus().attached_sai(id)
    }
    fn attach_sai(&mut self, id: u8, route: Vec<(BusSignal, u16)>) -> Result<(), String> {
        if self.wired_sai(id).is_some() {
            return Err("SAI block is occupied".into());
        }
        let n = usize::from(id - 1);
        self.soc_mut()
            .bus_mut()
            .sai_port(n / 2, n % 2)
            .ok_or("missing SAI block")?
            .set_route(route);
        Ok(())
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
