//! Active-low chip selects keyed by GPIO port × 16 + pin.
use essiun_peripheral_ip::spi_device::SpiPort;

#[derive(Clone, Debug, Default)]
pub struct ChipSelects {
    ports: u16,
    masks: [u16; 16],
    levels: [u16; 16],
}

impl ChipSelects {
    pub fn rebuild(&mut self, buses: &[SpiPort]) {
        *self = Self::default();
        for d in buses.iter().flat_map(SpiPort::devices) {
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
