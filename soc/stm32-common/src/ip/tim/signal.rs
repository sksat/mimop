//! On-chip signals that timer inputs select in place of a pad.
//! Each signal is one bit of a word that the SoC drives.
use super::{Tim, TimDmaRequests, TimInstance, reg::*};
use mimop::time::Tick;

/// COMP1 output.
pub const COMP1: u32 = 1;
/// COMP2 output.
pub const COMP2: u32 = 2;
/// Low-speed external oscillator.
pub const LSE: u32 = 1 << 2;
/// Low-speed internal oscillator.
pub const LSI: u32 = 1 << 3;
/// Multispeed internal oscillator.
pub const MSI: u32 = 1 << 4;
/// Low-power internal oscillator.
pub const CSI: u32 = 1 << 5;
/// Divided HSE.
pub const HSE_DIV: u32 = 1 << 6;
/// First clock output.
pub const MCO1: u32 = 1 << 7;
/// Second clock output.
pub const MCO2: u32 = 1 << 8;
/// RTC kernel clock.
pub const RTC_CLK: u32 = 1 << 9;
/// RTC wake-up interrupt.
pub const RTC_WAKEUP: u32 = 1 << 10;
/// Frame synchronization of SAI1 block A.
pub const SAI1_FS_A: u32 = 1 << 20;
/// Frame synchronization of SAI1 block B.
pub const SAI1_FS_B: u32 = 1 << 21;
/// Frame synchronization of SAI2 block A.
pub const SAI2_FS_A: u32 = 1 << 22;
/// Frame synchronization of SAI2 block B.
pub const SAI2_FS_B: u32 = 1 << 23;
/// The four SAI signals above, in the order of [`crate::ip::sai::Fabric::frame_syncs`].
pub const SAI_FS: u32 = 15 << 20;
/// Frame synchronization of SPDIFRX.
pub const SPDIF_FRAME: u32 = 1 << 24;
/// The pad of the input itself, which the SoC samples separately.
pub const PAD: u32 = 1 << 31;
/// Free-running clocks.
pub const CLOCKS: u32 = 0x3fc;
const FIRST_CLOCK: usize = 2;

/// Analog watchdog `watchdog` (1 to 3) of ADC `adc` (1 to 3).
pub const fn watchdog(adc: u32, watchdog: u32) -> u32 {
    1 << (11 + (adc - 1) * 3 + watchdog - 1)
}

/// Registers that change which signals a timer observes.
pub(super) fn selects(offset: u32) -> bool {
    matches!(
        offset,
        CR2 | SMCR | CCMR1 | CCMR2 | CCER | OR | CCMR3 | 0x60 | 0x68
    )
}

/// A clock with an integer ratio to the CPU clock, counted in half periods.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Wave {
    // Half periods per tick.
    rate: u64,
    unit: u64,
    phase: u64,
    from: u64,
}
impl Wave {
    fn next(&self) -> Option<Tick> {
        (self.rate != 0).then(|| Tick(self.from + (self.unit - self.phase).div_ceil(self.rate)))
    }
    /// Whether the level at `now` differs from the one at the last call.
    fn advance(&mut self, now: Tick) -> bool {
        if self.rate == 0 || now.0 <= self.from {
            return false;
        }
        let total = u128::from(now.0 - self.from) * u128::from(self.rate) + u128::from(self.phase);
        self.from = now.0;
        self.phase = (total % u128::from(self.unit)) as u64;
        (total / u128::from(self.unit)) & 1 != 0
    }
}

/// Current levels, their listeners, and the clocks that a listener keeps running.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(super) struct Signals {
    levels: u32,
    #[serde(skip)]
    used: [u32; 16],
    #[serde(skip)]
    all: u32,
    waves: Option<Box<[Wave; 8]>>,
}
impl Signals {
    pub(super) fn subscribe<I: TimInstance>(&mut self, i: usize, t: &Tim<I>) {
        self.used[i] = (0..6).fold(0, |mask, input| mask | t.listens(input)) & !PAD;
        self.collect();
    }
    pub(super) fn unsubscribe(&mut self, i: usize) {
        self.used[i] = 0;
        self.collect();
    }
    fn collect(&mut self) {
        self.all = self.used.iter().fold(0, |mask, used| mask | used);
    }
    pub(super) fn reroute<I: TimInstance>(&mut self, i: usize, t: &mut Tim<I>, before: [u32; 6]) {
        self.subscribe(i, t);
        for (input, before) in before.into_iter().enumerate() {
            let mask = t.listens(input);
            if mask != before && (mask | before) & !PAD != 0 {
                t.prime_signal(input, mask & self.levels != 0);
            }
        }
    }
}

/// Timers that a signal change reached.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Driven {
    /// Bitmap of timer indices.
    pub timers: u16,
    /// Capture events of each timer.
    pub captured: [u8; 16],
}
impl Driven {
    fn merge(&mut self, other: Self) {
        self.timers |= other.timers;
        for (all, new) in self.captured.iter_mut().zip(other.captured) {
            *all |= new;
        }
    }
}

impl<const N: usize> TimDmaRequests<N> {
    /// Signals that at least one timer input observes.
    pub fn observed(&self) -> u32 {
        self.3.all
    }
    /// Drive the signals in `mask` to `levels`.
    pub fn drive<I: TimInstance>(
        &mut self,
        timers: &mut [Tim<I>],
        mask: u32,
        levels: u32,
        now: Tick,
    ) -> Driven {
        let levels = self.3.levels & !mask | levels & mask;
        let changed = self.3.levels ^ levels;
        self.3.levels = levels;
        let mut driven = Driven::default();
        if changed & self.3.all == 0 {
            return driven;
        }
        for (i, t) in timers.iter_mut().enumerate() {
            if self.3.used[i] & changed == 0 {
                continue;
            }
            driven.timers |= 1 << i;
            for input in 0..6 {
                let observed = t.listens(input);
                if observed & changed == 0 {
                    continue;
                }
                let high = observed & levels != 0;
                match input {
                    _ if !t.enabled => t.prime_signal(input, high),
                    0..=3 => driven.captured[i] |= self.capture(i, t, input, high, now),
                    4 => {
                        self.pulsed(i, t, |t| t.sample_etr(1, high, now));
                    }
                    _ => t.sample_ocref_clear(high, now),
                }
            }
        }
        if self.propagate(timers, now) {
            driven.timers = (1 << timers.len()) - 1;
        }
        driven
    }
    /// Run the observed clocks. `hz` maps a signal to its frequency, zero when stopped.
    pub fn bind_clocks(&mut self, hclk: u32, now: Tick, hz: impl Fn(u32) -> u32) {
        let clocks = self.3.all & CLOCKS;
        if clocks == 0 {
            if self.3.waves.take().is_some() {
                self.3.levels &= !CLOCKS;
            }
            return;
        }
        let unit = u64::from(hclk.max(1));
        for (i, wave) in self
            .3
            .waves
            .get_or_insert_with(Default::default)
            .iter_mut()
            .enumerate()
        {
            let bit = 1 << (i + FIRST_CLOCK);
            let rate = if clocks & bit != 0 {
                2 * u64::from(hz(bit))
            } else {
                0
            };
            if (wave.rate, wave.unit) != (rate, unit) {
                let phase = if wave.unit == 0 {
                    0
                } else {
                    (u128::from(wave.phase) * u128::from(unit) / u128::from(wave.unit)) as u64
                };
                *wave = Wave {
                    rate,
                    unit,
                    phase,
                    from: now.0,
                };
            }
        }
    }
    /// The next edge of an observed clock.
    pub fn clock_deadline(&self) -> Option<Tick> {
        self.3.waves.as_ref()?.iter().filter_map(Wave::next).min()
    }
    /// Deliver every clock edge up to `now`.
    pub fn sync_clocks<I: TimInstance>(&mut self, timers: &mut [Tim<I>], now: Tick) -> Driven {
        let mut driven = Driven::default();
        while let Some(due) = self.clock_deadline().filter(|&due| due <= now) {
            let mut levels = self.3.levels;
            for (i, wave) in self.3.waves.as_mut().unwrap().iter_mut().enumerate() {
                if wave.advance(due) {
                    levels ^= 1 << (i + FIRST_CLOCK);
                }
            }
            driven.merge(self.drive(timers, CLOCKS, levels, due));
        }
        driven
    }
    /// Count the clock edges of an interval in which no timer runs.
    pub fn skip_clocks(&mut self, now: Tick) {
        let Some(waves) = self.3.waves.as_mut() else {
            return;
        };
        for (i, wave) in waves.iter_mut().enumerate() {
            if wave.advance(now) {
                self.3.levels ^= 1 << (i + FIRST_CLOCK);
            }
        }
    }
}
