//! Serial deadlines share one event barrier on both RP chips.
use crate::{dw_apb_i2c::network::Network, pl022::Spi, spi::SpiBus};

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

    pub fn defer(
        &self,
        off: u64,
        ticks: u64,
        stable: Option<u64>,
        spis: [&mut Spi; 2],
        bus: &mut SpiBus,
        i2c: &mut Network,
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
    }
}

// RP2040 §2.15.5 and RP2350 §8.1.5. Recovery requires a running reference.
#[test]
fn resus_latches_until_clear() {
    let mut r = Resus::default();
    r.sample(0x106, 0, 120_000_000, Some(6_000_000), false);
    r.sample(0x106, 119, 120_000_000, Some(6_000_000), false);
    assert!(!r.latched);
    r.sample(0x106, 120, 120_000_000, Some(6_000_000), false);
    assert!(r.latched);
    r.control(0x10106);
    assert!(!r.latched);
    r.control(0x1106);
    assert!(r.latched);
}

#[derive(Default, Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Resus {
    pub latched: bool,
    missing_since: Option<u64>,
}

impl Resus {
    pub fn control(&mut self, ctrl: u32) {
        if ctrl & 0x10000 != 0 {
            self.latched = false;
        } else if ctrl & 0x1000 != 0 {
            self.latched = true;
        }
        self.missing_since = None;
    }

    pub fn sample(
        &mut self,
        ctrl: u32,
        now: u64,
        ticks_per_sec: u64,
        reference: Option<u64>,
        running: bool,
    ) {
        if self.latched || running || ctrl & 0x100 == 0 || reference.is_none() {
            self.missing_since = None;
            return;
        }
        let start = *self.missing_since.get_or_insert(now);
        let ticks = (ticks_per_sec * u64::from(ctrl & 255)).div_ceil(reference.unwrap().max(1));
        if now.saturating_sub(start) >= ticks {
            self.latched = true;
        }
    }
}
