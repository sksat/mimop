//! Frequency of clk_sys.
//!
//! A `Tick` inside an RP SoC is one clk_sys cycle. Everything that does not run from clk_sys,
//! and everything outside the chip, counts *time*: periods of the nominal frequency. Both are
//! the same until the firmware selects another frequency.
use mimop::derived_clock::DerivedClock;

/// `RESET` is the frequency that the clock registers select after a reset.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SysClock<const NOMINAL: u64, const RESET: u64> {
    time: DerivedClock,
    hz: u64,
    /// Frequency that the clock registers selected when they were last looked at.
    selected: u64,
    /// Without the boot ROM and its clock setup, clk_sys starts with the nominal frequency and
    /// follows the registers once the firmware changes what they select.
    follows: bool,
    boot_rom: bool,
    fixed: bool,
}

impl<const NOMINAL: u64, const RESET: u64> Default for SysClock<NOMINAL, RESET> {
    fn default() -> Self {
        Self {
            time: DerivedClock::new(1, 1),
            hz: NOMINAL,
            selected: RESET,
            follows: false,
            boot_rom: false,
            fixed: false,
        }
    }
}

impl<const NOMINAL: u64, const RESET: u64> SysClock<NOMINAL, RESET> {
    /// Counts time in ticks.
    pub fn timebase(&self) -> &DerivedClock {
        &self.time
    }

    /// Time at a tick.
    #[inline]
    pub fn time(&self, tick: u64) -> u64 {
        self.time.at(tick)
    }

    /// First tick at which the time has come.
    #[inline]
    pub fn tick(&self, time: u64) -> u64 {
        self.time.tick_of(time)
    }

    /// Time that passes in `ticks` from `start` on.
    pub fn span(&self, start: u64, ticks: u64) -> u64 {
        self.time(start.saturating_add(ticks)) - self.time(start)
    }

    pub fn hz(&self) -> u64 {
        self.hz
    }

    /// The boot ROM runs, so clk_sys follows the registers from the reset on.
    pub fn start_from_reset(&mut self) {
        self.boot_rom = true;
        self.follows = true;
    }

    /// The clock registers return to their reset values.
    pub fn reset(&mut self) {
        self.selected = RESET;
        self.follows = self.boot_rom;
    }

    /// Keeps the nominal frequency whatever the firmware selects.
    pub fn set_fixed(&mut self, tick: u64, fixed: bool) {
        self.fixed = fixed;
        self.apply(tick);
    }

    pub fn fixed(&self) -> bool {
        self.fixed
    }

    /// Takes the frequency that the registers select. A stopped clk_sys keeps its last
    /// frequency as the unit of the ticks. Returns whether the frequency changed.
    pub fn select(&mut self, tick: u64, hz: Option<u64>) -> bool {
        let Some(hz) = hz.filter(|&hz| hz != 0) else {
            return false;
        };
        self.follows |= self.selected != hz;
        self.selected = hz;
        self.apply(tick)
    }

    fn apply(&mut self, tick: u64) -> bool {
        let hz = if self.follows && !self.fixed {
            self.selected
        } else {
            NOMINAL
        };
        let changed = hz != self.hz;
        if changed {
            self.hz = hz;
            self.time.set_ratio(tick, hz, NOMINAL);
        }
        changed
    }

    pub fn valid(&self) -> bool {
        self.hz != 0 && self.selected != 0 && self.time.valid()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Clock = SysClock<125_000_000, 6_000_000>;

    #[test]
    fn a_direct_boot_follows_the_registers_after_their_first_change() {
        let mut c = Clock::default();
        assert!(!c.select(10, Some(6_000_000)));
        assert_eq!(
            (c.hz(), c.time(1000), c.tick(1000)),
            (125_000_000, 1000, 1000)
        );
        assert!(c.select(1000, Some(12_500_000)));
        assert_eq!(
            (c.time(1001), c.tick(1011), c.span(1000, 5)),
            (1010, 1002, 50)
        );
        assert!(!c.select(1100, None));
        assert!(c.select(1100, Some(250_000_000)));
        assert_eq!(
            (c.time(1100), c.time(1102), c.tick(2001)),
            (2000, 2001, 1102)
        );
        c.reset();
        assert!(c.select(1200, Some(6_000_000)));
        assert_eq!(c.hz(), 125_000_000);
    }

    #[test]
    fn the_boot_rom_starts_from_the_ring_oscillator() {
        let mut c = Clock::default();
        c.start_from_reset();
        assert!(c.select(0, Some(6_000_000)));
        assert_eq!(c.time(6), 125);
        c.set_fixed(6, true);
        assert_eq!((c.hz(), c.time(7)), (125_000_000, 126));
    }
}
