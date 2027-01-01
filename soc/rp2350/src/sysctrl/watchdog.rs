//! RP2350 WATCHDOG register block, with the cached deadline used by the scheduler.
//!
//! The counter decrements on the ticks of its generator in the TICKS block (§8.5), which the
//! watchdog holds as a copy.

use mimop::derived_clock::DerivedClock;
use mimop_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x400d_8000;
const WATCHDOG_MASK: u32 = 0x00ff_ffff;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WatchdogCause {
    Timer,
    Force,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Watchdog {
    ctrl: u32,
    /// Counter when the generator had the count `counted`.
    remaining: u32,
    counted: u64,
    generator: DerivedClock,
    set_at: u64,
    scratch: [u32; 8],
    triggered: bool,
    reason: u32,
    // Cache: restore_caches derives it from the saved counter and generator.
    #[serde(skip)]
    deadline: u64,
}

impl Default for Watchdog {
    fn default() -> Self {
        Self {
            ctrl: 0x0700_0000,
            remaining: 0,
            counted: 0,
            generator: DerivedClock::new(1, 0),
            set_at: 0,
            scratch: [0; 8],
            triggered: false,
            reason: 0,
            deadline: u64::MAX,
        }
    }
}

impl Watchdog {
    /// For `ticks` from `start` on, the counter or its generator stands still.
    pub(crate) fn defer(&mut self, start: u64, ticks: u64, clock: bool, reference: bool) {
        if clock {
            self.rebase(start);
            self.set_at = start.saturating_add(ticks);
        }
        if reference {
            self.generator.defer(start, ticks);
        }
        if clock {
            self.counted = self.generator.at(self.set_at);
        }
        self.refresh_deadline();
    }

    /// The tick generator changed its rate or phase.
    pub(crate) fn set_reference(&mut self, now: u64, generator: &DerivedClock) {
        self.rebase(now);
        self.generator.clone_from(generator);
        self.counted = self.generator.at(now);
        self.refresh_deadline();
    }

    /// Derive the next deadline from the saved counter and generator.
    pub fn restore_caches(&mut self) {
        self.refresh_deadline();
    }

    fn time(&self, now: u64) -> u32 {
        if self.ctrl & (1 << 30) == 0 {
            return self.remaining;
        }
        let elapsed = self.generator.at(now).saturating_sub(self.counted);
        self.remaining
            .saturating_sub(elapsed.min(u64::from(u32::MAX)) as u32)
    }

    fn refresh_deadline(&mut self) {
        self.deadline = if self.triggered {
            self.set_at
        } else if self.ctrl & (1 << 30) != 0 && self.generator.running() {
            let end = self.counted.saturating_add(self.remaining.into());
            self.generator.tick_of(end).max(self.set_at)
        } else {
            u64::MAX
        };
    }

    fn rebase(&mut self, now: u64) {
        self.remaining = self.time(now);
        self.counted = self.generator.at(now);
        self.set_at = now;
    }

    #[inline]
    pub fn watchdog_deadline(&self) -> u64 {
        self.deadline
    }

    pub fn scratch(&self, index: usize) -> u32 {
        self.scratch[index]
    }

    pub fn set_scratch(&mut self, index: usize, value: u32) {
        self.scratch[index] = value;
    }

    pub fn clear_reason(&mut self) {
        self.reason = 0;
    }

    pub fn fire(&mut self, now: u64) -> WatchdogCause {
        let cause = if self.triggered {
            WatchdogCause::Force
        } else {
            WatchdogCause::Timer
        };
        self.reason = if cause == WatchdogCause::Force { 2 } else { 1 };
        self.ctrl &= !(1 << 30);
        self.triggered = false;
        self.rebase(now);
        self.remaining = 0;
        self.deadline = u64::MAX;
        cause
    }

    pub fn fire_timer(&mut self, now: u64) {
        self.triggered = false;
        self.fire(now);
    }

    pub fn read(&self, off: u32, now: u64) -> u32 {
        match off {
            0 => self.ctrl | self.time(now),
            8 => self.reason,
            0xc..=0x28 => self.scratch[((off - 0xc) / 4) as usize],
            _ => 0,
        }
    }

    pub fn write(&mut self, off: u32, val: u32, kind: WriteKind, now: u64) {
        match off {
            0 => {
                self.rebase(now);
                let next = kind.apply(self.ctrl, val);
                self.ctrl = next & 0x4700_0000;
                self.triggered |= next & (1 << 31) != 0;
                self.refresh_deadline();
            }
            4 => {
                self.rebase(now);
                self.remaining = val & WATCHDOG_MASK;
                self.refresh_deadline();
            }
            0xc..=0x28 => {
                let r = &mut self.scratch[((off - 0xc) / 4) as usize];
                *r = kind.apply(*r, val);
            }
            _ => {}
        }
    }
}

impl mimop::state::RestoreState for Watchdog {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.generator.valid() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState(
                "Watchdog state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {
        self.restore_caches();
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fire_records_timer_or_force_and_keeps_scratch() {
        let mut w = Watchdog::default();
        w.write(0xc + 7 * 4, 0x1234, WriteKind::Normal, 0);
        w.write(4, 3, WriteKind::Normal, 0);
        w.write(0, 1 << 30, WriteKind::Set, 0);
        w.set_reference(0, &generator(12));
        assert_eq!(w.fire(450), WatchdogCause::Timer);
        assert_eq!(w.read(8, 450), 1);
        assert_eq!(w.read(0, 450) & ((1 << 30) | WATCHDOG_MASK), 0);
        assert_eq!(w.watchdog_deadline(), u64::MAX);
        assert_eq!(w.read(0xc + 7 * 4, 450), 0x1234);
        w.write(0, 1 << 31, WriteKind::Set, 451);
        assert_eq!(w.fire(451), WatchdogCause::Force);
        assert_eq!(w.read(8, 451), 2);
        w.write(8, u32::MAX, WriteKind::Normal, 451);
        assert_eq!(w.read(8, 451), 2);
    }

    /// A generator with one tick in `cycles` cycles of a 12 MHz clk_ref.
    fn generator(cycles: u64) -> DerivedClock {
        DerivedClock::new(150 * cycles, 12)
    }

    #[test]
    fn the_counter_follows_its_generator() {
        let mut w = Watchdog::default();
        w.write(4, 10, WriteKind::Normal, 0);
        w.write(0, 1 << 30, WriteKind::Set, 0);
        assert_eq!(w.watchdog_deadline(), u64::MAX);
        w.set_reference(0, &generator(24));
        assert_eq!(w.watchdog_deadline(), 3000);
        assert_eq!(w.read(0, 1500) & WATCHDOG_MASK, 5);
        assert_eq!(w.read(0, 2999) & WATCHDOG_MASK, 1);
        // The new rate applies to the count that remains.
        w.set_reference(1500, &generator(12));
        assert_eq!(w.watchdog_deadline(), 2250);
        w.write(4, 10, WriteKind::Normal, 1510);
        assert_eq!(w.watchdog_deadline(), 3000);
    }

    #[test]
    fn a_stopped_counter_keeps_the_grid_of_its_generator() {
        let mut w = Watchdog::default();
        w.write(4, 10, WriteKind::Normal, 0);
        w.write(0, 1 << 30, WriteKind::Set, 0);
        w.set_reference(0, &generator(12));
        w.defer(160, 200, true, false);
        assert_eq!(w.watchdog_deadline(), 1650);
        w.defer(360, 200, false, true);
        assert_eq!(w.watchdog_deadline(), 1850);
    }
}
