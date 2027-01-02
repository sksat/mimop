//! Serial deadlines share one event barrier on both RP chips. The I2C blocks run from clk_sys
//! and count ticks. SPI and USB count time, and `tick` converts their deadlines.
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
        tick: impl Fn(u64) -> u64,
    ) -> u64 {
        let spi = tick(bus.running_due(spis, self.spi.map(|mask| off & mask != 0), stable));
        let i2c = i2c.running_due(self.i2c.map(|mask| off & mask != 0));
        let usb = if off & self.usb == 0 {
            tick(usb_due)
        } else {
            u64::MAX
        };
        spi.min(i2c).min(usb)
    }

    pub fn defer(
        &self,
        off: u64,
        ticks: u64,
        time: u64,
        stable: Option<u64>,
        spis: [&mut Spi; 2],
        bus: &mut SpiBus,
        i2c: &mut Network,
        tick: impl Fn(u64) -> u64,
    ) {
        let [a, b] = spis;
        let spi = self.spi.map(|mask| off & mask != 0);
        if spi.contains(&true) {
            bus.defer([a, b], spi, time);
            i2c.set_spi_due(tick(
                a.next_event(stable)
                    .min(b.next_event(stable))
                    .min(bus.due()),
            ));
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
    let watch = |r: &mut Resus, now, sys, reference| {
        r.watch(0x106, now, 120_000_000, sys, reference);
        r.expire(now);
    };
    watch(&mut r, 0, None, None);
    assert_eq!(r.due, None);
    watch(&mut r, 0, None, Some(6_000_000));
    watch(&mut r, 119, None, Some(6_000_000));
    assert_eq!((r.latched, r.due), (false, Some(120)));
    watch(&mut r, 120, None, Some(6_000_000));
    assert_eq!((r.latched, r.due), (true, None));
    r.control(0x10106);
    assert!(!r.latched);
    r.control(0x1106);
    assert!(r.latched);
}

// A clock without an edge in the interval looks stopped.
#[test]
fn resus_takes_a_slow_clock_for_a_stopped_one() {
    for (sys, due) in [(1_000_000, None), (999_999, Some(120))] {
        let mut r = Resus::default();
        r.watch(0x106, 0, 120_000_000, Some(sys), Some(6_000_000));
        assert_eq!(r.due, due);
    }
}

#[derive(Default, Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Resus {
    pub latched: bool,
    /// Tick at which the present loss of `clk_sys` has lasted for the timeout.
    pub due: Option<u64>,
}

impl Resus {
    pub fn control(&mut self, ctrl: u32) {
        if ctrl & 0x10000 != 0 {
            self.latched = false;
        } else if ctrl & 0x1000 != 0 {
            self.latched = true;
        }
        self.due = None;
    }

    /// Takes the frequencies that `clk_sys` and `clk_ref` have from now on.
    pub fn watch(
        &mut self,
        ctrl: u32,
        now: u64,
        ticks_per_sec: u64,
        sys: Option<u64>,
        reference: Option<u64>,
    ) {
        let timeout = u64::from(ctrl & 255);
        self.due = reference
            .filter(|&hz| {
                hz != 0
                    && ctrl & 0x100 != 0
                    && !self.latched
                    && sys.unwrap_or(0).saturating_mul(timeout) < hz
            })
            .map(|hz| {
                self.due
                    .unwrap_or_else(|| now + (ticks_per_sec * timeout).div_ceil(hz))
            });
    }

    /// Switches `clk_sys` to `clk_ref` when the timeout has passed.
    pub fn expire(&mut self, now: u64) -> bool {
        let expired = self.due.is_some_and(|due| due <= now);
        if expired {
            self.latched = true;
            self.due = None;
        }
        expired
    }
}
