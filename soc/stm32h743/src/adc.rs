//! STM32H743/H753 revision V ADC (RM0433 §25).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Block {
    Adc12,
    Adc3,
}
impl Block {
    pub const fn gate(self) -> (u32, u32) {
        use crate::rcc::registers::*;
        match self {
            Self::Adc12 => (AHB1ENR, 5),
            Self::Adc3 => (AHB4ENR, 24),
        }
    }
}

mod clock;
mod data;
mod inputs;
mod sequencer;
mod triggers;
use inputs::Inputs;
pub use inputs::Pad;
use sequencer::Scan;
mod registers;
use mimop_core::time::Tick;
use registers::*;
use serde::{Deserialize, Serialize};

pub type Ratio = (u64, u64);
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clocks {
    pub bus: bool,
    pub kernel: Option<Ratio>,
    /// Unreduced SYSCLK divisors from Rcc::adc_sclk.
    pub sclk: Option<Ratio>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    Boost,
    Locked,
    MissingPcsel,
}
type Write = Result<Option<Limit>, &'static str>;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Common {
    ccr: u32,
    clocks: Clocks,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Ldo,
    Calibration,
    Enable,
    Latency,
    Sample,
    Sar,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Unit {
    scan: Scan,
    #[serde(with = "mimop_core::state::array")]
    r: [u32; 51],
    linear: [u32; 6],
    phase: Phase,
    remaining: u32,
    /// Fraction of a half-cycle already consumed, independent of clock source.
    credit: Ratio,
}
impl Default for Unit {
    fn default() -> Self {
        let mut r = [0; 51];
        r[CR] = DEEP;
        r[CFG] = CAL;
        for i in [9, 45, 47] {
            r[i] = 0x3ffffff;
        }
        Self {
            r,
            linear: [0; 6],
            scan: Scan::default(),
            phase: Phase::Idle,
            remaining: 0,
            credit: (0, 1),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Adc {
    inputs: Inputs,
    units: [Unit; 3],
    common: [Common; 2],
    now: u64,
    hz: u32,
}
impl Default for Adc {
    fn default() -> Self {
        Self {
            units: Default::default(),
            common: Default::default(),
            now: 0,
            hz: 64_000_000,
            inputs: Inputs::default(),
        }
    }
}
impl Block {
    fn units(self) -> std::ops::Range<usize> {
        match self {
            Self::Adc12 => 0..2,
            Self::Adc3 => 2..3,
        }
    }
}
impl Adc {
    pub fn reset(&mut self, b: Block, now: Tick) {
        self.sync(now);
        for i in b.units() {
            self.units[i] = Unit::default()
        }
        self.common[b as usize].ccr = 0;
    }
    pub fn set_clocks(&mut self, b: Block, c: Clocks, now: Tick) {
        self.sync(now);
        self.common[b as usize].clocks = c;
    }
    pub fn set_cpu_hz(&mut self, hz: u32, now: Tick) {
        self.sync(now);
        self.hz = hz;
    }
    pub fn irq(&self, b: Block) -> bool {
        self.common[b as usize].clocks.bus
            && b.units().any(|i| {
                let r = &self.units[i].r;
                r[0] & r[1] != 0
            })
    }
}
