//! RP2350 TICKS generators, datasheet §8.5. Each divides clk_ref for one destination.
//!
//! A generator with a divider of 0 gives no ticks. Without the boot ROM and its clock setup,
//! every generator except that of the watchdog gives a tick each microsecond until the
//! firmware configures it.
use crate::timer::SYS_CLK_HZ;
use mimop::derived_clock::DerivedClock;
use mimop_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x4010_8000;
// 0 and 1 belong to the SysTick of each core.
pub const TIMER0: usize = 2;
pub const TIMER1: usize = 3;
pub const WATCHDOG: usize = 4;
pub const RISCV: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Ticks {
    ctrl: [u32; 6],
    cycles: [u32; 6],
    generators: [DerivedClock; 6],
    /// Frequencies of clk_sys and clk_ref.
    rates: [u64; 2],
    /// The firmware has not written the registers of a generator since the reset.
    preset: [bool; 6],
    boot_rom: bool,
}

impl Default for Ticks {
    fn default() -> Self {
        let mut ticks = Self {
            ctrl: [0; 6],
            cycles: [0; 6],
            generators: std::array::from_fn(|_| DerivedClock::new(1, 0)),
            rates: [SYS_CLK_HZ, super::clocks::ROSC_HZ],
            preset: std::array::from_fn(|i| i != WATCHDOG),
            boot_rom: false,
        };
        ticks.regenerate(0);
        ticks
    }
}

impl Ticks {
    pub(crate) fn defer(&mut self, start: u64, ticks: u64) {
        for generator in &mut self.generators {
            generator.defer(start, ticks);
        }
    }

    pub(crate) fn generator(&self, index: usize) -> &DerivedClock {
        &self.generators[index]
    }

    pub(crate) fn valid(&self) -> bool {
        self.rates[0] != 0 && self.generators.iter().all(DerivedClock::valid)
    }

    /// The boot ROM runs, so the generators follow their registers from the reset on.
    pub(crate) fn start_from_reset(&mut self, now: u64) {
        self.boot_rom = true;
        self.reset(now);
    }

    pub(crate) fn reset(&mut self, now: u64) {
        let old = std::mem::take(self);
        self.generators = old.generators;
        self.rates = old.rates;
        self.boot_rom = old.boot_rom;
        if self.boot_rom {
            self.preset = [false; 6];
        }
        for generator in &mut self.generators {
            generator.restart(now);
        }
        self.regenerate(now);
    }

    /// clk_sys, whose cycles are the ticks here, or clk_ref changes its frequency.
    /// A stopped clk_ref has frequency 0.
    pub(crate) fn set_rates(&mut self, now: u64, sys: u64, reference: u64) {
        if self.rates != [sys, reference] {
            self.rates = [sys, reference];
            self.regenerate(now);
        }
    }

    fn regenerate(&mut self, now: u64) {
        let [sys, reference] = self.rates;
        for i in 0..6 {
            let (ticks, counts) = if self.preset[i] {
                (sys, 1_000_000)
            } else if self.running(i) && self.cycles[i] != 0 {
                (sys * u64::from(self.cycles[i]), reference)
            } else {
                (1, 0)
            };
            self.generators[i].set_ratio(now, ticks, counts);
        }
    }

    pub fn running(&self, index: usize) -> bool {
        self.ctrl[index] & 1 != 0
    }

    pub fn read(&self, offset: u32, now: u64) -> u32 {
        if offset >= 0x48 {
            return 0;
        }
        let i = (offset / 12) as usize;
        match offset % 12 {
            0 => self.ctrl[i] | (u32::from(self.running(i)) << 1),
            4 => self.cycles[i],
            _ => {
                let elapsed = self.generators[i].phase_of(now, self.cycles[i].into());
                self.cycles[i] - elapsed as u32
            }
        }
    }

    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind, now: u64) {
        if offset >= 0x48 {
            return;
        }
        let i = (offset / 12) as usize;
        let before = (self.ctrl[i], self.cycles[i]);
        match offset % 12 {
            0 => self.ctrl[i] = kind.apply(self.ctrl[i], value) & 1,
            4 => self.cycles[i] = kind.apply(self.cycles[i], value) & 0x1ff,
            _ => return,
        }
        let rewritten = offset % 12 == 4 && self.running(i);
        if self.preset[i] || rewritten || before != (self.ctrl[i], self.cycles[i]) {
            self.preset[i] = false;
            self.generators[i].restart(now);
            self.regenerate(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clocked() -> Ticks {
        let mut t = Ticks::default();
        t.set_rates(0, 150_000_000, 12_000_000);
        t
    }

    #[test]
    fn six_generators_running_ro_and_aliases() {
        let mut t = clocked();
        for i in 0..6 {
            assert_eq!(t.read(i * 12, 0), 0);
        }
        t.write(28, 0x3ff, WriteKind::Normal, 0);
        t.write(24, 3, WriteKind::Normal, 0);
        assert_eq!(t.read(24, 0), 3);
        assert_eq!(t.read(28, 0), 0x1ff);
        assert_eq!(t.read(32, 0), 0x1ff);
        t.write(32, 0, WriteKind::Normal, 0);
        t.write(24, 2, WriteKind::Clr, 0);
        assert_eq!(t.read(24, 0), 3);
        t.write(24, 1, WriteKind::Xor, 0);
        assert_eq!(t.read(24, 0), 0);
    }

    #[test]
    fn count_follows_clk_ref_and_restarts_with_the_divider() {
        let mut t = clocked();
        t.write(4, 12, WriteKind::Normal, 0);
        t.write(0, 1, WriteKind::Normal, 0);
        for (now, count) in [(0, 12), (75, 6), (149, 1), (150, 12)] {
            assert_eq!(t.read(8, now), count, "tick {now}");
        }
        t.write(4, 8, WriteKind::Normal, 75);
        assert_eq!(t.read(8, 125), 4);
        // clk_ref halves: the elapsed part of the period stays.
        t.set_rates(125, 150_000_000, 6_000_000);
        assert_eq!(t.read(8, 175), 2);
        t.write(0, 1, WriteKind::Clr, 175);
        assert_eq!(t.read(8, 1000), 8);
    }

    #[test]
    fn generators_start_preset_only_without_the_boot_rom() {
        let mut t = Ticks::default();
        assert_eq!(t.generator(TIMER0).at(1500), 10);
        assert_eq!(t.generator(WATCHDOG).at(1500), 0);
        t.set_rates(1500, 75_000_000, 12_000_000);
        assert_eq!(t.generator(TIMER0).at(2250), 20);
        // The first write selects the registers, here a divider of 0.
        t.write(24, 1, WriteKind::Normal, 2250);
        assert!(!t.generator(TIMER0).running());
        t.start_from_reset(2250);
        assert!((0..6).all(|i| !t.generator(i).running()));
    }
}
