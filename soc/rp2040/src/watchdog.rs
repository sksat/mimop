//! RP2040 WATCHDOG (§4.7). The counter uses the fixed global TIMER microsecond grid.
//!
//! Model assumptions: LOAD=0 fires on the next grid boundary, TRIGGER fires
//! at the end of its write tick, and a fired watchdog disables its counter.
//! PAUSE_DBG0/1 freeze the counter while the respective core is debug-halted.
//! It also stands still without clk_sys (§2.11). Its tick generator runs from clk_ref
//! and keeps the grid going for TIMER and SysTick.
//! PAUSE_JTAG has no effect because there is no JTAG/DAP-access model.

use crate::bus::WriteKind;
use crate::timer::TICKS_PER_US;

const COUNT_MASK: u32 = 0x00ff_ffff;
const CTRL_MASK: u32 = 0x4700_0000;
const ENABLE: u32 = 1 << 30;
const TRIGGER: u32 = 1 << 31;
const PAUSE_DBG0: u32 = 1 << 25;
const PAUSE_DBG1: u32 = 1 << 26;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WatchdogCause {
    Timer,
    Force,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Watchdog {
    ctrl: u32,
    reason: u32,
    scratch: [u32; 8],
    tick: u32,
    count_at_ref: u32,
    ref_tick: u64,
    dec: u32,
    deadline: u64,
    force_pending: bool,
    debug_halted: [bool; 2],
    paused: bool,
    stopped: bool,
}

impl Default for Watchdog {
    fn default() -> Self {
        Self {
            ctrl: 0x0700_0000,
            reason: 0,
            scratch: [0; 8],
            tick: 0x200,
            count_at_ref: 0,
            ref_tick: 0,
            dec: 1,
            deadline: u64::MAX,
            force_pending: false,
            debug_halted: [false; 2],
            paused: false,
            stopped: false,
        }
    }
}

impl Watchdog {
    pub(crate) fn defer(&mut self, n: u64) {
        self.ref_tick = self.ref_tick.saturating_add(n);
        self.deadline = self.deadline.saturating_add(n);
    }
    pub fn new() -> Self {
        Self::default()
    }
    pub fn contains(addr: u32) -> bool {
        (0x4005_8000..0x4005_9000).contains(&addr)
    }
    pub fn tick_configured(&self) -> bool {
        self.tick & 0x200 != 0 && self.tick & 0x1ff != 0
    }
    #[inline]
    pub fn deadline(&self) -> u64 {
        self.deadline
    }

    fn count_at(&self, now: u64) -> u32 {
        if self.ctrl & ENABLE == 0 || self.paused {
            return self.count_at_ref;
        }
        let boundaries = (now / TICKS_PER_US).saturating_sub(self.ref_tick / TICKS_PER_US);
        let decrement = boundaries.saturating_mul(u64::from(self.dec));
        self.count_at_ref
            .saturating_sub(decrement.min(u64::from(u32::MAX)) as u32)
    }

    fn timer_deadline(&self) -> u64 {
        if self.ctrl & ENABLE == 0 || self.paused {
            return u64::MAX;
        }
        let n = u64::from(self.count_at_ref.div_ceil(self.dec)).max(1);
        (self.ref_tick / TICKS_PER_US)
            .saturating_add(n)
            .saturating_mul(TICKS_PER_US)
    }

    fn reschedule(&mut self) {
        self.deadline = if self.force_pending {
            self.ref_tick
        } else {
            self.timer_deadline()
        };
    }

    fn refresh_pause(&mut self, now: u64) {
        let paused = self.stopped
            || (self.ctrl & PAUSE_DBG0 != 0 && self.debug_halted[0])
            || (self.ctrl & PAUSE_DBG1 != 0 && self.debug_halted[1]);
        if paused != self.paused {
            self.count_at_ref = self.count_at(now);
            self.ref_tick = now;
            self.paused = paused;
        }
        self.reschedule();
    }

    pub(crate) fn set_stopped(&mut self, stopped: bool, now: u64) {
        if stopped != self.stopped {
            self.stopped = stopped;
            self.refresh_pause(now);
        }
    }

    pub fn set_debug_halted(&mut self, halted: [bool; 2], now: u64) {
        self.debug_halted = halted;
        self.refresh_pause(now);
    }

    pub fn read(&self, offset: u32, now: u64) -> u32 {
        match offset {
            0 => self.ctrl | self.count_at(now),
            4 => 0,
            8 => self.reason,
            0x0c..=0x28 if offset & 3 == 0 => self.scratch[((offset - 0x0c) / 4) as usize],
            0x2c => self.tick | (u32::from(self.tick & 0x200 != 0) << 10),
            _ => 0,
        }
    }

    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind, now: u64) {
        match offset {
            0 => {
                let remaining = self.count_at(now);
                let next = kind.apply(self.ctrl, value);
                self.ctrl = next & CTRL_MASK;
                self.count_at_ref = remaining;
                self.ref_tick = now;
                if next & TRIGGER != 0 {
                    self.force_pending = true;
                }
                self.refresh_pause(now);
            }
            4 => {
                self.count_at_ref = kind.apply(0, value) & COUNT_MASK;
                self.ref_tick = now;
                self.reschedule();
            }
            0x0c..=0x28 if offset & 3 == 0 => {
                let reg = &mut self.scratch[((offset - 0x0c) / 4) as usize];
                *reg = kind.apply(*reg, value);
            }
            0x2c => self.tick = kind.apply(self.tick, value) & 0x3ff,
            _ => {}
        }
    }

    pub fn set_decrement(&mut self, dec: u32, now: u64) {
        assert!(dec > 0);
        self.count_at_ref = self.count_at(now);
        self.ref_tick = now;
        self.dec = dec;
        self.reschedule();
    }

    pub fn fire(&mut self, now: u64) -> WatchdogCause {
        let cause = if self.force_pending {
            WatchdogCause::Force
        } else {
            WatchdogCause::Timer
        };
        self.reason = if cause == WatchdogCause::Force { 2 } else { 1 };
        self.ctrl &= !ENABLE;
        self.count_at_ref = 0;
        self.ref_tick = now;
        self.force_pending = false;
        self.deadline = u64::MAX;
        cause
    }

    pub fn fire_timer(&mut self, now: u64) {
        self.force_pending = false;
        self.fire(now);
    }

    pub fn reset_run(&mut self) {
        let dec = self.dec;
        *self = Self::new();
        self.dec = dec;
    }

    pub fn scratch(&self, index: usize) -> u32 {
        self.scratch[index]
    }
    pub fn set_scratch(&mut self, index: usize, value: u32) {
        self.scratch[index] = value;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reset_masks_aliases_and_tick() {
        let mut w = Watchdog::new();
        assert_eq!(w.read(0, 0), 0x0700_0000);
        assert_eq!(w.read(0x2c, 0), 0x600);
        w.write(0x2c, 1, WriteKind::Set, 0);
        assert_eq!(w.read(0x2c, 0), 0x601);
        w.write(0x2c, 0x200, WriteKind::Clr, 0);
        assert_eq!(w.read(0x2c, 0), 1);
        w.write(4, u32::MAX, WriteKind::Set, 0);
        assert_eq!(w.read(4, 0), 0);
        assert_eq!(w.read(0, 0) & COUNT_MASK, COUNT_MASK);
        w.write(4, 1, WriteKind::Xor, 0);
        assert_eq!(w.read(0, 0) & COUNT_MASK, 1);
    }
    #[test]
    fn countdown_pause_reload_and_grid() {
        let mut w = Watchdog::new();
        w.set_decrement(2, 0);
        w.write(4, 5, WriteKind::Normal, 125);
        w.write(0, ENABLE, WriteKind::Set, 125);
        assert_eq!(w.deadline(), 500);
        assert_eq!(w.read(0, 125) & COUNT_MASK, 5);
        assert_eq!(w.read(0, 250) & COUNT_MASK, 3);
        w.write(0, ENABLE, WriteKind::Clr, 250);
        assert_eq!(w.read(0, 1000) & COUNT_MASK, 3);
        w.write(0, ENABLE, WriteKind::Set, 1000);
        assert_eq!(w.deadline(), 1250);
        w.set_decrement(1, 1000);
        assert_eq!(w.deadline(), 1375);
        w.write(4, 0, WriteKind::Normal, 1000);
        assert_eq!(w.deadline(), 1125);
        assert_eq!(w.read(0, 1125) & COUNT_MASK, 0);
    }
    #[test]
    fn trigger_self_clears_and_wins() {
        let mut w = Watchdog::new();
        w.write(0, TRIGGER, WriteKind::Set, 42);
        assert_eq!(w.read(0, 42) & TRIGGER, 0);
        assert_eq!(w.deadline(), 42);
        assert_eq!(w.fire(42), WatchdogCause::Force);
        assert_eq!(w.read(8, 43), 2);
        assert_eq!(w.deadline(), u64::MAX);
        w.reset_run();
        assert_eq!(w.read(8, 43), 0);
        w.set_decrement(2, 0);

        w.write(4, 2, WriteKind::Normal, 0);
        w.write(0, ENABLE, WriteKind::Set, 0);
        assert_eq!(w.deadline(), 125);
        w.write(0, TRIGGER, WriteKind::Set, 125);
        assert_eq!(w.fire(125), WatchdogCause::Force);
        assert_eq!(w.read(8, 126), 2);
    }

    #[test]
    fn tick_register_does_not_gate_counter() {
        let mut w = Watchdog::new();
        w.set_decrement(2, 0);
        w.write(0x2c, 0, WriteKind::Normal, 0);
        w.write(4, 3, WriteKind::Normal, 0);
        w.write(0, ENABLE, WriteKind::Set, 0);
        assert_eq!(w.deadline(), 250);
        assert_eq!(w.read(0, 126) & COUNT_MASK, 1);
        assert_eq!(w.read(0, 251) & COUNT_MASK, 0);
    }

    #[test]
    fn ctrl_pause_bits_recompute_while_debug_halted() {
        let mut w = Watchdog::new();
        w.set_decrement(2, 0);
        w.set_debug_halted([true, false], 0);
        w.write(4, 4, WriteKind::Normal, 0);
        w.write(0, ENABLE, WriteKind::Set, 0);
        assert_eq!(w.deadline(), u64::MAX);
        w.write(0, PAUSE_DBG0, WriteKind::Clr, 125);
        assert_eq!(w.deadline(), 375);
        w.write(0, PAUSE_DBG0, WriteKind::Set, 125);
        assert_eq!(w.deadline(), u64::MAX);
        w.set_debug_halted([false, false], 500);
        assert_eq!(w.deadline(), 750);
    }

    #[test]
    fn datasheet_pause_bit_positions() {
        let mut w = Watchdog::new();
        w.set_debug_halted([true, false], 0);
        w.write(4, 4, WriteKind::Normal, 0);
        w.write(0, ENABLE, WriteKind::Set, 0);
        assert_eq!(w.deadline(), u64::MAX);
        w.write(0, 1 << 25, WriteKind::Clr, 0);
        assert_eq!(w.deadline(), 500);
        w.set_debug_halted([false, true], 0);
        assert_eq!(w.deadline(), u64::MAX);
        w.write(0, 1 << 26, WriteKind::Clr, 0);
        assert_eq!(w.deadline(), 500);
    }
}
