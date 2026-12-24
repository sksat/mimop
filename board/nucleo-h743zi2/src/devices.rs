use super::*;
use essiun_core::bus_device::BusSignal;
use essiun_stm32h743::gpio::{Pad, pad_key};

impl<M: Model> PinWiring for Mb1364<M> {
    type Pad = Pad;

    fn wired(&self) -> &[(BusDeviceSpec, u8)] {
        &self.devices
    }

    fn wired_mut(&mut self) -> &mut Vec<(BusDeviceSpec, u8)> {
        &mut self.devices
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
        essiun_stm32h743::af::bus_af(port, pin, signal, n).map(|af| format!("AF{af}"))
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
        model: SpiDeviceModel,
        cs: Option<Pad>,
        sck: Pad,
        mosi: Option<Pad>,
        miso: Option<Pad>,
    ) {
        self.system.attach_spi_device_routed(
            SpiId::ALL[usize::from(id - 1)],
            model,
            cs,
            (sck, mosi, miso),
        );
    }

    fn attach_i2c_routed(&mut self, id: u8, model: I2cDeviceModel, scl: Pad, sda: Pad) {
        self.system
            .attach_i2c_device_routed(I2cId::ALL[usize::from(id - 1)], model, (scl, sda));
    }
}
