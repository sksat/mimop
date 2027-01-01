//! RM0433 §26. DAC transfers follow the APB1 clock.
use crate::tim::TimId;
use mimop::time::Tick;
use serde::{Deserialize, Serialize};

pub(crate) const GATE: (u32, u32) = (crate::rcc::registers::APB1LENR, 29);
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
    Exti9,
    Tim(usize),
    Lptim(usize),
    Hrtim(usize),
}
const EN: u32 = 1;
const TEN: u32 = 2;
const TSEL: u32 = 0x3c;
const TIMERS: [TimId; 8] = {
    use TimId::*;
    [Tim1, Tim2, Tim4, Tim5, Tim6, Tim7, Tim8, Tim15]
};
const MODE: u32 = 7;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Dac {
    buffer: mimop_stm32_common::ip::dac::Buffer,
    pub dma: mimop_stm32_common::ip::dac::Dma,
    cr: u32,
    mcr: u32,
    dhr: [u32; 2],
    dor: [u32; 2],
    waves: [mimop_stm32_common::ip::dac::Wave; 2],
    pending: [Option<(Tick, u32)>; 2],
}

// §26.4.4 Each format views the same 12 holding bits.
fn fields(offset: u32) -> impl Iterator<Item = (usize, u32, u32, u32)> {
    let group = (offset - 8) / 12;
    let (width, shift, lsb, mask) = match (offset - 8) % 12 {
        0 => (16, 0, 0, 4095),
        4 => (16, 4, 0, 4095),
        _ => (8, 0, 4, 255),
    };
    (0..2)
        .filter(move |&i| group == 2 || group == i)
        .map(move |i| {
            let pos = shift + if group == 2 { i * width } else { 0 };
            (i as usize, pos, lsb, mask)
        })
}

fn check_cr(v: u32) -> Result<(), &'static str> {
    for c in [v, v >> 16] {
        // §26.4.2 Table 229. TSEL=0 is software.
        if c & TEN != 0 {
            match (c & TSEL) >> 2 {
                0..=13 => {}
                _ => return Err("DAC reserved trigger"),
            }
        }
    }
    Ok(())
}

impl Dac {
    pub fn irq(&self) -> bool {
        self.dma.irq(self.cr)
    }
    fn selection(&self, i: usize) -> u32 {
        let c = self.cr >> (16 * i);
        if c & (TEN | EN) == TEN | EN {
            (c & TSEL) >> 2
        } else {
            0
        }
    }
    pub(crate) fn timers(&self) -> impl Iterator<Item = usize> + '_ {
        (0..2).filter_map(|i| match self.selection(i) {
            n @ 1..=8 => Some(TIMERS[n as usize - 1] as usize),
            _ => None,
        })
    }
    pub(crate) fn watches_exti9(&self) -> bool {
        self.selection(0) == 13 || self.selection(1) == 13
    }
    pub(crate) fn check_hold_clock(&self, ready: bool) -> Result<(), &'static str> {
        mimop_stm32_common::ip::dac::Buffer::check_hold_clock(self.cr, self.mcr, ready)
    }
    pub(crate) fn low_power_mask(&self) -> u8 {
        (0..2).fold(0, |m, i| match self.selection(i) {
            n @ 11..=12 => m | 1 << (n - 11),
            _ => m,
        })
    }
    pub(crate) fn trigger(&mut self, source: Trigger, due: Tick) -> Result<(), &'static str> {
        for i in 0..2 {
            let selected = match self.selection(i) {
                13 => source == Trigger::Exti9,
                n @ 1..=8 => Trigger::Tim(TIMERS[n as usize - 1] as usize) == source,
                n @ 9..=10 => Trigger::Hrtim(n as usize - 9) == source,
                n @ 11..=12 => Trigger::Lptim(n as usize - 11) == source,
                _ => false,
            };
            if selected {
                self.dma.trigger(self.cr, i);
                if self.pending[i].is_some() {
                    return Err("DAC overlapping hardware triggers");
                }
                self.pending[i] =
                    Some((due, self.waves[i].trigger(self.cr >> (16 * i), self.dhr[i])));
            }
        }
        Ok(())
    }
    pub(crate) fn deadline(&self) -> Option<Tick> {
        self.pending
            .iter()
            .flatten()
            .map(|p| p.0)
            .chain(self.buffer.deadline())
            .min()
    }
    pub(crate) fn complete(&mut self, at: Tick) {
        self.buffer.sync(at, self.cr);
        for i in 0..2 {
            if let Some((due, v)) = self.pending[i]
                && due <= at
            {
                self.dor[i] = v;
                self.pending[i] = None;
            }
        }
    }

    pub(crate) fn valid(&self) -> bool {
        self.cr & 0x80008000 == 0
            && self.pending.iter().flatten().all(|(_, v)| *v <= 4095)
            && check_cr(self.cr).is_ok()
            && self.waves.iter().all(|w| w.valid())
            && self.mcr & !0x70007 == 0
            && self.dhr.iter().chain(&self.dor).all(|v| *v <= 4095)
    }
    pub(crate) fn read(&self, offset: u32) -> Result<u32, &'static str> {
        Ok(match offset {
            0 => self.cr,
            4 => (0..2).fold(0, |v, i| {
                v | (u32::from(
                    self.pending[i].is_some() && self.cr >> (i * 16) & (TEN | TSEL) == TEN,
                ) << i)
            }),
            0x34 => self.dma.status() | self.buffer.read(52),
            8..=0x28 => fields(offset).fold(0, |value, (i, pos, lsb, mask)| {
                value | ((self.dhr[i] >> lsb) & mask) << pos
            }),
            0x2c => self.dor[0],
            0x30 => self.dor[1],
            0x38 | 64..=76 => self.buffer.read(offset),
            0x3c => self.mcr,
            _ => return Err("DAC sample-and-hold"),
        })
    }
    pub(crate) fn write(
        &mut self,
        offset: u32,
        mut v: u32,
        due: Tick,
        now: Tick,
        hz: u32,
    ) -> Result<(), &'static str> {
        let next = Tick(now.0 + (due.0 - now.0) / 3);
        match offset {
            0 => {
                // §26.4.7 TSEL is locked while the channel is enabled.
                for shift in [0, 16] {
                    if self.cr >> shift & EN != 0 {
                        let mask = TSEL << shift;
                        v = (v & !mask) | (self.cr & mask);
                    }
                }
                check_cr(v)?;
                self.buffer.write(0, v, self.cr, self.mcr, now, hz);
                for (i, wave) in self.waves.iter_mut().enumerate() {
                    if v >> (16 * i) & 0xc0 == 0 {
                        *wave = Default::default();
                    }
                }
                self.cr = v & 0x7fff7fff;
                self.dma.configure(self.cr);
            }
            4 => {
                for i in 0..2 {
                    if v & (1 << i) != 0 && self.cr >> (16 * i) & (TEN | TSEL) == TEN {
                        let cr = self.cr >> (16 * i);
                        if cr & 0xc0 == 0 {
                            self.pending[i] = Some((next, self.dhr[i]));
                        } else if self.pending[i].is_some() {
                            return Err("DAC overlapping waveform triggers");
                        } else {
                            self.pending[i] = Some((due, self.waves[i].trigger(cr, self.dhr[i])));
                        }
                    }
                }
            }
            8..=0x28 => {
                for (i, pos, lsb, mask) in fields(offset) {
                    self.dma.acknowledge(i);
                    self.dhr[i] = ((v >> pos) & mask) << lsb;
                    if self.cr >> (16 * i) & TEN == 0 {
                        self.pending[i] = Some((next, self.dhr[i]));
                    }
                }
            }
            0x2c | 0x30 => {}
            0x34 => self.dma.clear(v),
            0x38 | 64..=76 => self.buffer.write(offset, v, self.cr, self.mcr, now, hz),
            0x3c => {
                // §26.7.16 Each MODE field is locked by its own EN bit.

                for shift in [0, 16] {
                    if self.cr >> shift & 0x4001 == 0 {
                        let mask = MODE << shift;
                        self.mcr = (self.mcr & !mask) | (v & mask);
                    }
                }
            }
            _ => return Err("DAC sample-and-hold"),
        }
        Ok(())
    }
    /// §§26.4.3, 26.4.6, 26.4.11. Voltage in 1/4096 mV relative to VREF+.
    pub(crate) fn output(&self, i: usize, internal: bool, reference: u32) -> Option<u32> {
        let mode = self.mcr >> (16 * i) & MODE;
        let connected = mimop_stm32_common::ip::dac::Buffer::connected(mode, internal);
        (connected && self.cr >> (16 * i) & EN != 0).then(|| self.dor[i] * reference)
    }
}
