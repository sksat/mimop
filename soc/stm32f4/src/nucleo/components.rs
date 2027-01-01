use super::*;
use crate::gpio::{Pad, pad_key};
use mimop::bus_component::BusSignal;

impl<B: NucleoProfile> PinWiring for Nucleo64F4<B> {
    type Pad = Pad;

    fn wired(&self) -> &[(BusComponentSpec, u8)] {
        &self.components
    }

    fn wired_mut(&mut self) -> &mut Vec<(BusComponentSpec, u8)> {
        &mut self.components
    }

    fn instances(&self, spi: bool) -> Vec<u8> {
        if spi {
            B::Chip::SPI.iter().map(|id| id.index() as u8 + 1).collect()
        } else {
            I2cId::ALL.iter().map(|id| id.index() as u8 + 1).collect()
        }
    }

    fn pad(&self, name: &str) -> Option<(Pad, String)> {
        // LQFP64 omits PB11 and all of D except PD2. PH0/1 lie outside the snapshot.
        let pad = match self.pin_by_name(name) {
            Some(n @ (0..=26 | 28..=47 | 50)) => {
                (port_at(usize::from(n / 16))?, usize::from(n % 16))
            }
            _ if name == "PH0" => (PortId::H, 0),
            _ if name == "PH1" => (PortId::H, 1),
            _ => return None,
        };
        Some((pad, format!("P{:?}{}", pad.0, pad.1)))
    }

    fn route_error(&self, pad: Pad, signal: BusSignal, id: u8) -> Option<String> {
        self.soc()
            .bus()
            .bus_route_error(Self::pad_key(pad), signal, id)
    }
    fn route_label(&self, (port, pin): Pad, signal: BusSignal, n: u8) -> Option<String> {
        B::Chip::bus_af(port, pin, signal, n).map(|af| format!("AF{af}"))
    }

    fn pad_key(pad: Pad) -> u16 {
        pad_key(pad)
    }

    fn wired_audio(&self, id: u8) -> Option<&mimop::components::audio::AudioPort> {
        self.soc()
            .bus()
            .attached_audio(SpiId::ALL[usize::from(id - 1)])
    }
    fn audio_pair(&self) -> Option<(u8, u8)> {
        self.soc()
            .bus()
            .audio_pair()
            .map(|(m, s)| (m.index() as u8 + 1, s.index() as u8 + 1))
    }
    fn attach_audio_peer(
        &mut self,
        source: u8,
        id: u8,
        route: Vec<(BusSignal, u16)>,
    ) -> Result<(), String> {
        if B::Chip::SPI.len() != 4 || self.audio_pair().is_some() {
            return Err("no available paired I2S link".into());
        }
        let (main, secondary) = (
            SpiId::ALL[usize::from(source - 1)],
            SpiId::ALL[usize::from(id - 1)],
        );
        self.attach_audio_routed(id, route)?;
        self.soc_mut()
            .bus_mut()
            .wire_i2s(main, secondary)
            .map_err(|_| "invalid I2S pair".into())
    }
    fn attach_audio_routed(&mut self, id: u8, route: Vec<(BusSignal, u16)>) -> Result<(), String> {
        self.soc_mut()
            .bus_mut()
            .attach_audio(SpiId::ALL[usize::from(id - 1)], route)
    }

    fn sai_pad(&self, pad: Pad, signal: BusSignal, id: u8) -> Option<(u32, bool)> {
        mimop_stm32_common::ip::sai::component_pad(
            B::Chip::PIN_SIGNALS,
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
