//! RP2040 WATCHDOG (§4.7) and its tick generator, which TIMER and SysTick also count.
//!
//! Model assumptions: LOAD=0 fires on the next tick of the generator, TRIGGER fires
//! at the end of its write tick, and a fired watchdog disables its counter.
//! PAUSE_DBG0/1 freeze the counter while the respective core is debug-halted.
//! It also stands still without clk_sys (§2.11). Its tick generator runs from clk_ref.
//! Without the boot ROM and its clock setup the generator gives a tick each microsecond
//! until the firmware configures TICK.
//! PAUSE_JTAG has no effect because there is no JTAG/DAP-access model.

use crate::bus::WriteKind;
use crate::timer::TICKS_PER_US;
use mimop::derived_clock::DerivedClock;

const COUNT_MASK: u32 = 0x00ff_ffff;
/// Divider field of TICK.
const CYCLES: u32 = 0x1ff;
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

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Watchdog {
    ctrl: u32,
    reason: u32,
    scratch: [u32; 8],
    tick: u32,
    generator: DerivedClock,
    /// Frequencies of clk_sys and clk_ref.
    rates: [u64; 2],
    /// The firmware has not written TICK since a boot without the boot ROM.
    preset: bool,
    boot_rom: bool,
    count_at_ref: u32,
    /// Generator count at which `count_at_ref` applied.
    reference: u64,
    dec: u32,
    deadline: u64,
    force_at: Option<u64>,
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
            generator: DerivedClock::new(TICKS_PER_US, 1),
            rates: [crate::timer::SYS_CLK_HZ, crate::clocks::ROSC_HZ],
            preset: true,
            boot_rom: false,
            count_at_ref: 0,
            reference: 0,
            dec: 1,
            deadline: u64::MAX,
            force_at: None,
            debug_halted: [false; 2],
            paused: false,
            stopped: false,
        }
    }
}

impl Watchdog {
    pub(crate) fn defer(&mut self, now: u64, n: u64) {
        self.generator.defer(now, n);
        self.reschedule();
    }
    pub fn new() -> Self {
        Self::default()
    }
    /// The boot ROM runs, so the generator follows TICK from the reset on.
    pub(crate) fn start_from_reset(&mut self, now: u64) {
        self.boot_rom = true;
        self.preset = false;
        self.regenerate(now);
    }
    /// Checks a saved state before its first use.
    pub(crate) fn valid(&self) -> bool {
        self.generator.valid() && self.rates[0] != 0 && self.dec != 0
    }
    pub(crate) fn generator(&self) -> &DerivedClock {
        &self.generator
    }
    /// clk_sys, whose cycles are the ticks here, or clk_ref changes its frequency.
    /// A stopped clk_ref has frequency 0.
    pub(crate) fn set_rates(&mut self, now: u64, sys: u64, reference: u64) {
        self.rates = [sys, reference];
        self.regenerate(now);
    }
    fn regenerate(&mut self, now: u64) {
        let [sys, reference] = self.rates;
        let cycles = u64::from(self.tick & CYCLES);
        if self.preset {
            self.generator.set_ratio(now, sys, 1_000_000);
        } else if self.tick_configured() {
            self.generator.set_ratio(now, sys * cycles, reference);
        } else {
            self.generator.set_ratio(now, sys, 0);
        }
        self.reschedule();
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
        let boundaries = self.generator.at(now).wrapping_sub(self.reference);
        let decrement = boundaries.saturating_mul(u64::from(self.dec));
        self.count_at_ref
            .saturating_sub(decrement.min(u64::from(u32::MAX)) as u32)
    }

    fn timer_deadline(&self) -> u64 {
        if self.ctrl & ENABLE == 0 || self.paused {
            return u64::MAX;
        }
        let n = u64::from(self.count_at_ref.div_ceil(self.dec)).max(1);
        self.generator.tick_of(self.reference.saturating_add(n))
    }

    fn reschedule(&mut self) {
        self.deadline = self.force_at.unwrap_or_else(|| self.timer_deadline());
    }

    fn refresh_pause(&mut self, now: u64) {
        let paused = self.stopped
            || (self.ctrl & PAUSE_DBG0 != 0 && self.debug_halted[0])
            || (self.ctrl & PAUSE_DBG1 != 0 && self.debug_halted[1]);
        if paused != self.paused {
            self.count_at_ref = self.count_at(now);
            self.reference = self.generator.at(now);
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
            0x2c => {
                let cycles = self.tick & CYCLES;
                let count = match self.generator.phase_of(now, cycles.into()) {
                    _ if self.preset => 0,
                    elapsed => cycles - elapsed as u32,
                };
                self.tick | u32::from(self.tick & 0x200 != 0) << 10 | count << 11
            }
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
                self.reference = self.generator.at(now);
                if next & TRIGGER != 0 {
                    self.force_at = Some(now);
                }
                self.refresh_pause(now);
            }
            4 => {
                self.count_at_ref = kind.apply(0, value) & COUNT_MASK;
                self.reference = self.generator.at(now);
                self.reschedule();
            }
            0x0c..=0x28 if offset & 3 == 0 => {
                let reg = &mut self.scratch[((offset - 0x0c) / 4) as usize];
                *reg = kind.apply(*reg, value);
            }
            0x2c => {
                self.tick = kind.apply(self.tick, value) & 0x3ff;
                self.preset = false;
                self.generator.restart(now);
                self.regenerate(now);
            }
            _ => {}
        }
    }

    pub fn set_decrement(&mut self, dec: u32, now: u64) {
        assert!(dec > 0);
        self.count_at_ref = self.count_at(now);
        self.reference = self.generator.at(now);
        self.dec = dec;
        self.reschedule();
    }

    pub fn fire(&mut self, now: u64) -> WatchdogCause {
        let cause = if self.force_at.is_some() {
            WatchdogCause::Force
        } else {
            WatchdogCause::Timer
        };
        self.reason = if cause == WatchdogCause::Force { 2 } else { 1 };
        self.ctrl &= !ENABLE;
        self.count_at_ref = 0;
        self.reference = self.generator.at(now);
        self.force_at = None;
        self.deadline = u64::MAX;
        cause
    }

    pub fn fire_timer(&mut self, now: u64) {
        self.force_at = None;
        self.fire(now);
    }

    pub fn reset_run(&mut self, now: u64) {
        let old = std::mem::take(self);
        self.dec = old.dec;
        self.generator = old.generator;
        self.rates = old.rates;
        self.boot_rom = old.boot_rom;
        self.preset = !old.boot_rom;
        self.generator.restart(now);
        self.regenerate(now);
    }

    /// TRIGGER is set, and the reset has not happened yet.
    pub(crate) fn forced(&self) -> bool {
        self.force_at.is_some()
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
        assert_eq!(w.read(0x2c, 0), 0xe01);
        w.write(0x2c, 0x200, WriteKind::Clr, 0);
        assert_eq!(w.read(0x2c, 0), 0x801);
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
        w.reset_run(43);
        assert_eq!(w.read(8, 43), 0);
        w.set_decrement(2, 43);

        w.write(4, 2, WriteKind::Normal, 43);
        w.write(0, ENABLE, WriteKind::Set, 43);
        assert_eq!(w.deadline(), 168);
        w.write(0, TRIGGER, WriteKind::Set, 168);
        assert_eq!(w.fire(168), WatchdogCause::Force);
        assert_eq!(w.read(8, 169), 2);
    }

    #[test]
    fn tick_divides_clk_ref() {
        let mut w = Watchdog::new();
        w.set_rates(0, 125_000_000, 12_000_000);
        w.write(0x2c, 0x200 | 24, WriteKind::Normal, 1000);
        w.write(4, 3, WriteKind::Normal, 1000);
        w.write(0, ENABLE, WriteKind::Set, 1000);
        assert_eq!(w.deadline(), 1750);
        // COUNT gives the clk_ref cycles left, and RUNNING follows ENABLE.
        assert_eq!(w.read(0x2c, 1000), 24 << 11 | 0x618);
        assert_eq!(w.read(0x2c, 1125), 12 << 11 | 0x618);
        // clk_sys slows down after one tick, clk_ref does not.
        w.set_rates(1250, 12_000_000, 12_000_000);
        assert_eq!((w.read(0, 1273) & COUNT_MASK, w.deadline()), (2, 1298));
        w.write(0x2c, 24, WriteKind::Normal, 1274);
        assert_eq!((w.read(0, 9999) & COUNT_MASK, w.deadline()), (1, u64::MAX));
        w.write(0x2c, 0x200 | 12, WriteKind::Normal, 2000);
        assert_eq!(w.deadline(), 2012);
        w.set_rates(2000, 12_000_000, 0);
        assert_eq!(w.deadline(), u64::MAX);
    }

    // §4.7.2: CYCLES is 0 after a reset, so there is no tick before its configuration.
    #[test]
    fn the_boot_rom_starts_without_a_tick() {
        let mut w = Watchdog::new();
        w.start_from_reset(0);
        w.write(4, 1, WriteKind::Normal, 0);
        w.write(0, ENABLE, WriteKind::Set, 0);
        assert_eq!(w.deadline(), u64::MAX);
        w.reset_run(500);
        assert_eq!(w.generator().next_change(500), u64::MAX);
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
