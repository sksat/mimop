//! RP2350 WATCHDOG register block, with the cached deadline used by the scheduler.
//!
//! The watchdog counter decrements on the TICKS watchdog generator grid, so
//! reads and writes rebase the remaining count against the current tick.

use crate::timer::SYS_CLK_HZ;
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
    remaining: u32,
    set_at: u64,
    tick_running: bool,
    scratch: [u32; 8],
    triggered: bool,
    reason: u32,
    // Cache: restore_caches derives it from the saved counter and rate.
    #[serde(skip)]
    deadline: u64,
    period_num: u128,
    period_den: u128,
}

impl Default for Watchdog {
    fn default() -> Self {
        Self {
            ctrl: 0x0700_0000,
            remaining: 0,
            set_at: 0,
            tick_running: false,
            scratch: [0; 8],
            triggered: false,
            reason: 0,
            deadline: u64::MAX,
            period_num: 150,
            period_den: 1,
        }
    }
}

impl Watchdog {
    pub(crate) fn defer(&mut self, n: u64) {
        self.set_at = self.set_at.saturating_add(n);
        self.deadline = self.deadline.saturating_add(n);
    }
    /// Reject invalid rate fractions before clock arithmetic can divide by zero.
    pub fn valid_saved_state(&self) -> bool {
        self.period_num != 0
            && self.period_den != 0
            && self.period_num <= u128::from(u64::MAX)
            && self.period_den <= u128::from(u64::MAX)
    }

    /// Derive the next deadline from the saved counter and rate.
    pub fn restore_caches(&mut self) {
        self.refresh_deadline();
    }

    fn time(&self, now: u64) -> u32 {
        if self.ctrl & (1 << 30) == 0 || !self.tick_running {
            self.remaining
        } else {
            let elapsed = (u128::from(now.saturating_sub(self.set_at)) * self.period_den
                / self.period_num)
                .min(u128::from(u32::MAX)) as u32;
            self.remaining.saturating_sub(elapsed)
        }
    }

    fn refresh_deadline(&mut self) {
        self.deadline = if self.triggered {
            self.set_at
        } else if self.ctrl & (1 << 30) != 0 && self.tick_running {
            let ticks = (u128::from(self.remaining) * self.period_num)
                .div_ceil(self.period_den)
                .min(u128::from(u64::MAX)) as u64;
            self.set_at.saturating_add(ticks)
        } else {
            u64::MAX
        };
    }

    fn rebase(&mut self, now: u64) {
        self.remaining = self.time(now);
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
        self.remaining = 0;
        self.set_at = now;
        self.deadline = u64::MAX;
        cause
    }

    pub fn fire_timer(&mut self, now: u64) {
        self.triggered = false;
        self.fire(now);
    }

    pub fn set_watchdog_tick_running(&mut self, running: bool, now: u64) {
        self.rebase(now);
        self.tick_running = running;
        self.refresh_deadline();
    }

    /// One watchdog decrement every `CYCLES[4]` cycles of clk_ref (datasheet
    /// §8.5); an unknown rate falls back to the emulator's 1 µs tick.
    pub fn set_watchdog_tick_rate(
        &mut self,
        running: bool,
        clk_ref_hz: Option<u64>,
        cycles: u32,
        now: u64,
    ) {
        self.rebase(now);
        self.tick_running = running;
        if let (Some(hz), true) = (clk_ref_hz, cycles != 0) {
            self.period_num = u128::from(SYS_CLK_HZ) * u128::from(cycles);
            self.period_den = u128::from(hz);
        } else {
            self.period_num = 150;
            self.period_den = 1;
        }
        self.refresh_deadline();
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
                let time = self.time(now);
                let old = self.ctrl;
                let next = kind.apply(old, val);
                self.ctrl = next & 0x4700_0000;
                self.remaining = time;
                self.set_at = now;
                self.triggered |= next & (1 << 31) != 0;
                self.refresh_deadline();
            }
            4 => {
                self.remaining = val & WATCHDOG_MASK;
                self.set_at = now;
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
        if self.valid_saved_state() {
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
        w.set_watchdog_tick_running(true, 0);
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

    #[test]
    fn watchdog_tick_rate_scales_the_deadline() {
        let mut w = Watchdog::default();
        w.write(4, 10, WriteKind::Normal, 0);
        w.write(0, 1 << 30, WriteKind::Set, 0);
        w.set_watchdog_tick_running(true, 0);
        assert_eq!(w.watchdog_deadline(), 1500);
        w.set_watchdog_tick_rate(true, Some(12_000_000), 24, 0);
        assert_eq!(w.watchdog_deadline(), 3000);
        assert_eq!(w.read(0, 1500) & WATCHDOG_MASK, 5);
        assert_eq!(w.read(0, 2999) & WATCHDOG_MASK, 1);
    }

    #[test]
    fn rate_change_rebases_the_remaining_count() {
        let mut w = Watchdog::default();
        w.write(4, 10, WriteKind::Normal, 0);
        w.write(0, 1 << 30, WriteKind::Set, 0);
        w.set_watchdog_tick_running(true, 0);
        assert_eq!(w.read(0, 750) & WATCHDOG_MASK, 5);
        w.set_watchdog_tick_rate(true, Some(12_000_000), 24, 750);
        assert_eq!(w.watchdog_deadline(), 2250);
        assert_eq!(w.read(0, 2250) & WATCHDOG_MASK, 0);
    }

    #[test]
    fn unknown_clock_or_zero_cycles_falls_back_to_one_us() {
        let mut w = Watchdog::default();
        w.write(4, 10, WriteKind::Normal, 0);
        w.write(0, 1 << 30, WriteKind::Set, 0);
        w.set_watchdog_tick_running(true, 0);
        w.set_watchdog_tick_rate(true, None, 12, 0);
        assert_eq!(w.watchdog_deadline(), 1500);
        w.set_watchdog_tick_rate(true, Some(12_000_000), 0, 0);
        assert_eq!(w.watchdog_deadline(), 1500);
    }
}
