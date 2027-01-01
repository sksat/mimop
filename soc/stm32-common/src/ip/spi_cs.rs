//! Active-low chip selects keyed by GPIO port × 16 + pin.
use crate::ip::gpio::PinDrive;
use mimop::components::spi_target::SpiPort;

/// A floating CS wire has a board pull-up, even when analog mode disables IDR.
pub(crate) fn resolve_cs(drive: [PinDrive; 16], external: &[Option<bool>; 16]) -> u16 {
    let mut levels = 0;
    for (pin, drive) in drive.into_iter().enumerate() {
        let high = match drive {
            PinDrive::High => true,
            PinDrive::Low => false,
            PinDrive::PullDown => external[pin].unwrap_or(false),
            PinDrive::PullUp | PinDrive::Undriven => external[pin].unwrap_or(true),
        };
        if high {
            levels |= 1 << pin;
        }
    }
    levels
}

#[derive(Clone, Debug, Default)]
pub struct ChipSelects {
    ports: u16,
    masks: [u16; 16],
    levels: [u16; 16],
}

impl ChipSelects {
    pub fn rebuild(&mut self, buses: &[SpiPort]) {
        *self = Self::default();
        for d in buses.iter().flat_map(SpiPort::components) {
            if let Some(key) = d.cs {
                let p = usize::from(key / 16);
                let bit = 1 << (key % 16);
                self.ports |= 1 << p;
                self.masks[p] |= bit;
                // A new attachment starts deselected, even on a shared low pin.
                if !d.selected {
                    self.levels[p] |= bit;
                }
            }
        }
    }

    pub fn ports(&self) -> u16 {
        self.ports
    }
    pub fn mask(&self, port: usize) -> u16 {
        self.masks[port]
    }
    pub fn changed(&mut self, port: usize, levels: u16) -> u16 {
        let old = std::mem::replace(&mut self.levels[port], levels);
        (old ^ levels) & self.masks[port]
    }

    pub fn publish(&mut self, buses: &mut [SpiPort], port: usize, levels: u16) {
        let mut changed = self.changed(port, levels);
        while changed != 0 {
            let pin = changed.trailing_zeros();
            changed &= changed - 1;
            for bus in &mut *buses {
                bus.set_cs_level(port as u16 * 16 + pin as u16, levels & (1 << pin) != 0);
            }
        }
    }

    pub fn sample(&mut self, buses: &mut [SpiPort], levels: impl Fn(usize) -> u16) {
        let mut ports = self.ports;
        while ports != 0 {
            let port = ports.trailing_zeros() as usize;
            ports &= ports - 1;
            self.publish(buses, port, levels(port));
        }
    }
}

use mimop::bus_component::BusSignal;

/// Both ends list SCK, MOSI and MISO in that order.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Wire {
    ends: [(u8, [u16; 3]); 2],
    #[serde(skip)]
    connected: bool,
}
impl Wire {
    pub fn new(
        master: (u8, [u16; 3]),
        slave: (u8, [u16; 3]),
        count: usize,
    ) -> Result<Box<Self>, mimop::board_io::InputError> {
        let ends = [master, slave];
        if master.0 == slave.0 || ends.iter().any(|&(n, _)| n == 0 || n as usize > count) {
            return Err(mimop::board_io::InputError::InvalidArgument(
                "SPI wiring".into(),
            ));
        }
        Ok(Box::new(Self {
            ends,
            connected: false,
        }))
    }
    pub fn contains(&self, bus: u8) -> bool {
        self.ends.iter().any(|end| end.0 == bus)
    }
    pub fn observes(&self, master: usize) -> bool {
        self.connected && usize::from(self.ends[0].0) == master + 1
    }
    pub fn connected_slave(&self) -> Option<usize> {
        self.connected.then(|| usize::from(self.slave_bus()) - 1)
    }
    pub fn slave_bus(&self) -> u8 {
        self.ends[1].0
    }
    pub fn refresh(&mut self, linked: impl Fn(usize, u16, BusSignal) -> bool) {
        use BusSignal::*;
        self.connected = self.ends.iter().all(|&(bus, pins)| {
            bus != 0
                && pins
                    .into_iter()
                    .zip([Sck, Mosi, Miso])
                    .all(|(pin, signal)| linked(bus as usize - 1, pin, signal))
        });
    }
    pub fn pair<'a, T>(
        &self,
        controllers: &'a mut [T],
        i: usize,
    ) -> Option<(&'a mut T, &'a mut T, usize)> {
        if !self.connected || self.ends[0].0 as usize != i + 1 {
            return None;
        }
        let j = self.ends[1].0 as usize - 1;
        let [master, slave] = controllers.get_disjoint_mut([i, j]).ok()?;
        Some((master, slave, j))
    }
}

#[cfg(test)]
mod tests {
    use crate::ip::gpio::{GpioPort, GpioPortCapabilities, GpioPortInstance, reg::*};

    #[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Port;

    impl GpioPortInstance for Port {
        fn capabilities(self) -> GpioPortCapabilities {
            GpioPortCapabilities {
                moder: 0,
                ospeedr: 0,
                pupdr: 0,
                pads: !0,
                brr: false,
            }
        }
    }

    #[test]
    fn cs_drive_precedes_external_input_then_pull_then_board_default() {
        let mut g = GpioPort::new(Port);
        for (mode, open_drain, odr, pull, external, high) in [
            (1, 0, 1, 0, Some(false), true),
            (1, 0, 0, 0, Some(true), false),
            (1, 1, 0, 0, Some(true), false),
            (1, 1, 1, 0, None, true),
            (1, 1, 1, 2, None, false),
            (0, 0, 0, 2, None, false),
            (0, 0, 0, 2, Some(true), true),
            (0, 0, 0, 1, None, true),
            (0, 0, 0, 1, Some(false), false),
            (0, 0, 0, 0, None, true),
            (2, 0, 0, 0, None, true),
            (3, 0, 0, 2, None, true),
            (3, 0, 0, 0, Some(false), false),
        ] {
            g.write(MODER, mode, !0);
            g.write(OTYPER, open_drain, !0);
            g.write(ODR, odr, !0);
            g.write(PUPDR, pull, !0);
            g.set_external(0, external);
            assert_eq!(
                g.cs_levels() & 1 != 0,
                high,
                "mode={mode} pull={pull} external={external:?}"
            );
        }
    }
}
