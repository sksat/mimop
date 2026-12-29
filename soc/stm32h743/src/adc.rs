//! STM32H743/H753 revision V ADC (RM0433 §25).
//!
//! Offsets are relative to the block (ADC2 at +0x100, common at +0x300).
//! Pass CPU ticks in chronological order. Synchronize before inspecting IRQ
//! or DMA levels. A stopped source freezes an active conversion.
//! ADC1, ADC2 and ADC3 have request indices 0, 1 and 2.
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
mod registers;
mod sequencer;
mod triggers;
use inputs::Inputs;
pub use inputs::Pad;
use mimop_core::time::Tick;
use registers::*;
use sequencer::Scan;
use serde::{Deserialize, Serialize};

/// CPU cycles per source cycles, before the revision V analog divider.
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
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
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

impl Adc {
    /// Validate against the current RCC outputs in ADC12, ADC3 order before resuming.
    pub fn valid(&self, now: Tick, clocks: [Clocks; 2]) -> bool {
        self.now <= now.0
            && self.hz != 0
            && self.common.iter().zip(clocks).all(|(c, expected)| {
                c.ccr & !0x1ffcf1f == 0
                    && c.clocks == expected
                    && [expected.kernel, expected.sclk]
                        .into_iter()
                        .flatten()
                        .all(|(n, d)| n != 0 && d != 0)
            })
            && self.units.iter().enumerate().all(|(i, u)| {
                u.valid_registers() && u.valid_phase() && u.valid_scan(i, &self.common[i / 2])
            })
    }
}
impl Unit {
    fn valid_phase(&self) -> bool {
        let cr = self.r[CR];
        let ready = self.r[0] & LDO != 0;
        if self.credit.0 >= self.credit.1
            || cr & DEEP != 0 && cr & REG != 0
            || ready != (cr & REG != 0 && self.phase != Phase::Ldo)
            || cr & (CAL | 1) != 0 && !ready
            || cr & 12 != 0 && cr & 1 == 0
            || (cr & CAL != 0) != (self.phase == Phase::Calibration)
        {
            return false;
        }
        let max = match self.phase {
            Phase::Idle => return self.remaining == 0 && self.credit == (0, 1),
            Phase::Ldo if cr & REG != 0 => 1,
            Phase::Enable if cr & 13 == 1 => 20,
            Phase::Calibration if cr & 1 == 0 => {
                if cr & 65536 != 0 {
                    330020
                } else {
                    2560
                }
            }
            Phase::Latency => 6,
            Phase::Sample => 1621,
            Phase::Sar => 17,
            _ => return false,
        };
        (1..=max).contains(&self.remaining)
    }
}
