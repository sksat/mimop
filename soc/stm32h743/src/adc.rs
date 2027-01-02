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

    fn units(self) -> std::ops::Range<usize> {
        match self {
            Self::Adc12 => 0..2,
            Self::Adc3 => 2..3,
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
pub(crate) use inputs::{TEMP_MV, VREF_MV, code, switches};
use mimop::time::Tick;
pub(crate) use registers::LINEAR;
use registers::*;
use sequencer::Scan;
use serde::{Deserialize, Serialize};

// RM0433 §25.4 and DS12110 §7.3.20. All phase lengths except LDORDY use half ADC cycles.
const CAL_HALF_CYCLES: u32 = 2 * 1280;
const LINEAR_CAL_HALF_CYCLES: u32 = 2 * 165010;
const TRIGGER_HALF_CYCLES: u32 = 2 * 2;
const PREEMPT_HALF_CYCLES: u32 = 2 * 3;
const SAMPLE_HALF_CYCLES: [u32; 8] = [3, 5, 17, 33, 65, 129, 775, 1621];
fn sar_half_cycles(bits: u32) -> u32 {
    bits + 1
}
fn enable_half_cycles(bits: u32) -> u32 {
    SAMPLE_HALF_CYCLES[0] + sar_half_cycles(bits)
}

/// CPU cycles per source cycles, before the revision V analog divider.
pub type Ratio = (u64, u64);
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clocks {
    pub bus: bool,
    pub kernel: Option<Ratio>,
    /// Synchronous clock ratio from Rcc::adc_sclk.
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
    alternate_slave: bool,
    cdr2_slave: bool,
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
    slave_delay: u32,
    scan: Scan,
    queue: mimop_stm32_common::ip::adc::InjectedQueue,
    #[serde(with = "mimop::state::array")]
    r: [u32; 51],
    linear: [u32; 6],
    phase: Phase,
    remaining: u32,
    /// Fraction of a half-cycle already consumed, independent of clock source.
    credit: Ratio,
    awd_out: u8,
}
impl Default for Unit {
    fn default() -> Self {
        let mut r = [0; 51];
        r[CR] = DEEPPWD;
        r[CFGR] = JQDIS;
        for i in [HTR1, HTR2, HTR3] {
            r[i] = THRESHOLD_MASK;
        }
        Self {
            r,
            slave_delay: 0,
            linear: [0; 6],
            scan: Scan::default(),
            queue: Default::default(),
            phase: Phase::Idle,
            remaining: 0,
            credit: (0, 1),
            awd_out: 0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Adc {
    pub(crate) dfsdm: Box<mimop_stm32_common::ip::dfsdm::Dfsdm>,
    pub(crate) dfsdm_enabled: bool,
    inputs: Inputs,
    units: [Unit; 3],
    common: [Common; 2],
    now: u64,
    hz: u32,
}
impl Default for Adc {
    fn default() -> Self {
        Self {
            dfsdm: Default::default(),
            dfsdm_enabled: false,
            units: Default::default(),
            common: Default::default(),
            now: 0,
            hz: 64_000_000,
            inputs: Inputs::default(),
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
    // RM0433 §25.4. Only free-running regular scans with no ADC IRQ
    // can advance independently of the CPU and other trigger sources.
    pub(crate) fn circular_units(&self) -> Option<u8> {
        let mut mask = 0;
        for (i, u) in self.units.iter().enumerate() {
            if u.phase == Phase::Idle {
                continue;
            }
            if u.r[IER] != 0
                || u.r[CR] & (ADSTART | JADSTART) != ADSTART
                || u.r[CFGR] & (CONT | DMNGT | EXTEN | JAUTO) != CONT | DMA_CIRCULAR
            {
                return None;
            }
            mask |= 1 << i;
        }
        (mask != 0).then_some(mask)
    }
    pub(crate) fn calibrating(&self) -> bool {
        self.units.iter().any(|u| u.phase == Phase::Calibration)
    }
    pub fn irq(&self, b: Block) -> bool {
        self.common[b as usize].clocks.bus
            && b.units().any(|i| {
                let r = &self.units[i].r;
                r[ISR] & r[IER] != 0
            })
    }

    /// Validate against the current RCC outputs in ADC12, ADC3 order before resuming.
    pub fn valid(&self, now: Tick, clocks: [Clocks; 2]) -> bool {
        self.now <= now.0
            && self.hz != 0
            && self.common.iter().zip(clocks).all(|(c, expected)| {
                c.ccr & !CCR_MASK == 0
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
        let ready = self.r[ISR] & LDORDY != 0;
        if self.slave_delay > SAMPLE_HALF_CYCLES[7] + 17
            || self.credit.0 >= self.credit.1
            || cr & DEEPPWD != 0 && cr & ADVREGEN != 0
            || ready != (cr & ADVREGEN != 0 && self.phase != Phase::Ldo)
            || cr & (ADCAL | ADEN) != 0 && !ready
            || cr & STARTS != 0 && cr & ADEN == 0
            || (cr & ADCAL != 0) != (self.phase == Phase::Calibration)
        {
            return false;
        }
        let max = match self.phase {
            Phase::Idle => return self.remaining == 0 && self.credit == (0, 1),
            Phase::Ldo if cr & ADVREGEN != 0 => 1,
            Phase::Enable if cr & (ADEN | STARTS) == ADEN => enable_half_cycles(16),
            Phase::Calibration if cr & ADEN == 0 => {
                if cr & ADCALLIN != 0 {
                    LINEAR_CAL_HALF_CYCLES
                } else {
                    CAL_HALF_CYCLES
                }
            }
            Phase::Latency => PREEMPT_HALF_CYCLES.max(TRIGGER_HALF_CYCLES + self.slave_delay),
            Phase::Sample => SAMPLE_HALF_CYCLES[7],
            Phase::Sar => sar_half_cycles(16),
            _ => return false,
        };
        (1..=max).contains(&self.remaining)
    }
}
