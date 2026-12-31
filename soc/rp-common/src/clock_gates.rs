//! Serial deadlines share one event barrier on both RP chips.
use crate::{dw_apb_i2c::network::Network, pl022::Spi, spi::SpiBus, usb::Link};

pub struct SerialGates {
    pub spi: [u64; 2],
    pub i2c: [u64; 2],
    pub usb: u64,
}

impl SerialGates {
    pub fn running_due(
        &self,
        off: u64,
        stable: Option<u64>,
        spis: [&Spi; 2],
        bus: &SpiBus,
        i2c: &Network,
        usb_due: u64,
    ) -> u64 {
        let spi = bus.running_due(spis, self.spi.map(|mask| off & mask != 0), stable);
        let i2c = i2c.running_due(self.i2c.map(|mask| off & mask != 0));
        let usb = if off & self.usb == 0 {
            usb_due
        } else {
            u64::MAX
        };
        spi.min(i2c).min(usb)
    }

    pub fn defer<const MHZ: u64>(
        &self,
        off: u64,
        ticks: u64,
        stable: Option<u64>,
        spis: [&mut Spi; 2],
        bus: &mut SpiBus,
        i2c: &mut Network,
        usb: &mut Link<MHZ>,
    ) {
        let [a, b] = spis;
        let spi = self.spi.map(|mask| off & mask != 0);
        if spi.contains(&true) {
            bus.defer([a, b], spi, ticks);
            i2c.set_spi_due(
                a.next_event(stable)
                    .min(b.next_event(stable))
                    .min(bus.due()),
            );
        }
        if off & (self.i2c[0] | self.i2c[1]) != 0 {
            i2c.defer_controllers(self.i2c.map(|mask| off & mask != 0), ticks);
        }
        if off & self.usb != 0 {
            usb.defer(ticks);
        }
    }
}
