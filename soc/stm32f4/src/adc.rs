//! STM32F411/F446 ADC1 (RM0383 §11, RM0390 §13).
//! t_STAB is zero. Inputs are sampled at the end of SMP; floating pads resolve
//! to zero in this deterministic model. Voltage codes use round(mV*4095/VDDA).
pub(crate) mod multi;
use crate::merge;
use mimop::time::Tick;
use mimop_stm32_common::ip::tim::trgo::Source;

// RM0383 §11.12.3 and RM0390 ADC_CR2.
fn source(cr: u32) -> Option<Source> {
    use Source::*;
    Some(match cr >> 24 & 15 {
        ch @ 0..=2 => Cc(0, ch as usize),
        n @ 3..=5 => Cc(1, n as usize - 2),
        6 => Trgo(1),
        7 => Cc(2, 0),
        8 => Trgo(2),
        9 => Cc(3, 3),
        n @ 10..=12 => Cc(4, n as usize - 10),
        13 => Cc(crate::tim::TimId::Eight.index(), 0),
        14 => Trgo(crate::tim::TimId::Eight.index()),
        _ => Exti11,
    })
}

pub mod reg {
    pub const SR: u32 = 0;
    pub const CR1: u32 = 4;
    pub const CR2: u32 = 8;
    pub const SMPR1: u32 = 12;
    pub const SMPR2: u32 = 16;
    pub const HTR: u32 = 0x24;
    pub const LTR: u32 = 0x28;
    pub const SQR1: u32 = 0x2c;
    pub const SQR2: u32 = 0x30;
    pub const SQR3: u32 = 0x34;
    pub const JSQR: u32 = 0x38;
    pub const DR: u32 = 0x4c;
    pub const CDR: u32 = 0x308;
    pub const CCR: u32 = 0x304;
    pub const CSR: u32 = 0x300;
}
pub mod bit {
    pub const AWD: u32 = 1;
    pub const EOC: u32 = 2;
    pub const JEOC: u32 = 4;
    pub const JSTRT: u32 = 8;
    pub const JSWSTART: u32 = 1 << 22;
    pub const STRT: u32 = 16;
    pub const OVR: u32 = 32;
    pub const ADON: u32 = 1;
    pub const CONT: u32 = 2;
    pub const DMA: u32 = 1 << 8;
    pub const DDS: u32 = 1 << 9;
    pub const EOCS: u32 = 1 << 10;
    pub const ALIGN: u32 = 1 << 11;
    pub const SWSTART: u32 = 1 << 30;
}
const MASKS: [u32; 20] = [
    0x3f,
    0x07c0_ffff,
    0x7f7f_0f03,
    u32::MAX,
    u32::MAX,
    0xfff,
    0xfff,
    0xfff,
    0xfff,
    0xfff,
    0xfff,
    0x00ff_ffff,
    0x3fff_ffff,
    0x3fff_ffff,
    0x003f_ffff,
    0xffff,
    0xffff,
    0xffff,
    0xffff,
    0xffff,
];
const SMP: [u64; 8] = [3, 15, 28, 56, 84, 112, 144, 480];

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct Adc {
    regs: [u32; 20],
    ccr: u32,
    pub(crate) vref_mv: u32,
    pub(crate) internal: mimop_stm32_common::ip::adc::Internal,
    pub(crate) host: [Option<u32>; 16],
    clock_div: u64,
    phase: u64,
    last_tick: Tick,
    clock_enabled: bool,
    remaining: u64,
    sample_remaining: u64,
    sampled: Option<u16>,
    active_channel: u8,
    active_bits: u8,
    position: u8,
    subgroup_remaining: u8,
    running: bool,
    injected: bool,
    injected_rank: u8,
    resume_regular: bool,
    starts: u8,
    skip_injected: bool,
    dma_pending: bool,
    dma_stopped: bool,
}
impl Adc {
    pub(crate) fn freeze(&mut self, dt: u64) {
        self.last_tick.0 = self.last_tick.0.saturating_add(dt);
    }
    pub fn new() -> Self {
        let mut regs = [0; 20];
        regs[reg::HTR as usize / 4] = 0xfff;
        Self {
            regs,
            ccr: 0,
            vref_mv: 3300,
            internal: Default::default(),
            host: [None; 16],
            clock_div: 2,
            phase: 0,
            last_tick: Tick(0),
            clock_enabled: false,
            remaining: 0,
            sample_remaining: 0,
            sampled: None,
            active_channel: 0,
            active_bits: 12,
            position: 0,
            subgroup_remaining: 0,
            running: false,
            injected: false,
            injected_rank: 0,
            resume_regular: false,
            starts: 0,
            skip_injected: false,
            dma_pending: false,
            dma_stopped: false,
        }
    }
    pub fn valid_saved_state(&self) -> bool {
        self.internal.valid()
            && self.vref_mv > 0
            && self.clock_div > 0
            && self.phase < self.clock_div
            && self.position < 16
            && self.injected_rank as u32 <= self.regs[14] >> 20
            && (!self.injected || self.running)
            && (!self.resume_regular || self.injected)
            && self.subgroup_remaining <= 8
            && self.active_channel < 32
            && matches!(self.active_bits, 6 | 8 | 10 | 12)
            && self
                .regs
                .iter()
                .enumerate()
                .all(|(i, v)| *v & !MASKS[i] == 0)
            && self.ccr & !0x00c3_ef1f == 0
            && self.host.iter().flatten().all(|v| *v <= self.vref_mv)
    }
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            reg::CCR => 0x00c3_ef00,
            reg::CSR => 0,
            o if o <= 0x38 => MASKS[o as usize / 4],
            _ => 0,
        }
    }
    pub fn host_millivolts(&self, channel: u8) -> Option<u32> {
        self.host.get(channel as usize).copied().flatten()
    }
    pub fn vref_mv(&self) -> u32 {
        self.vref_mv
    }
    pub fn peek(&self, offset: u32) -> u32 {
        match offset {
            reg::CSR => self.regs[0],
            reg::CCR => self.ccr,
            o if o <= reg::DR => self.regs[o as usize / 4],
            _ => 0,
        }
    }
    pub fn read(&mut self, offset: u32) -> u32 {
        let value = self.peek(offset);
        if offset == reg::DR {
            self.regs[0] &= !bit::EOC;
            self.dma_pending = false;
        }
        value
    }
    pub fn irq(&self) -> bool {
        let sr = self.regs[0];
        let cr = self.regs[1];
        sr & bit::AWD != 0 && cr & (1 << 6) != 0
            || sr & bit::EOC != 0 && cr & (1 << 5) != 0
            || sr & bit::JEOC != 0 && cr & (1 << 7) != 0
            || sr & bit::OVR != 0 && cr & (1 << 26) != 0
    }
    pub(crate) fn multi_dma(&self) -> bool {
        self.ccr & 31 != 0 && self.ccr & 0xc000 != 0
    }
    pub(crate) fn regular_due(&self, at: Tick) -> bool {
        !self.injected && self.next_event() == Some(at)
    }
    pub fn dma_request(&self) -> bool {
        self.dma_pending && !self.dma_stopped && self.regs[2] & bit::DMA != 0
    }
    pub fn dma_complete(&mut self) {
        if self.regs[2] & bit::DDS == 0 {
            self.dma_stopped = true;
        }
    }
    pub fn next_event(&self) -> Option<Tick> {
        if !self.clock_enabled || !self.running {
            return None;
        }
        let ticks = self
            .remaining
            .checked_mul(self.clock_div)?
            .checked_sub(self.phase)?;
        Some(Tick(self.last_tick.0.checked_add(ticks)?))
    }
    pub(crate) fn pending_sample(&self) -> Option<(u8, Tick)> {
        if !self.clock_enabled || !self.running || self.sampled.is_some() {
            return None;
        }
        let ticks = self
            .sample_remaining
            .checked_mul(self.clock_div)?
            .checked_sub(self.phase)?;
        Some((
            self.active_channel,
            Tick(self.last_tick.0.checked_add(ticks)?),
        ))
    }
    fn selected_channel(&self) -> u8 {
        if self.injected {
            let jsqr = self.regs[14];
            let slot = 3 - (jsqr >> 20) + u32::from(self.injected_rank);
            return ((jsqr >> (slot * 5)) & 31) as u8;
        }
        let p = self.position as u32;
        let (o, shift) = if p < 6 {
            (reg::SQR3, p * 5)
        } else if p < 12 {
            (reg::SQR2, (p - 6) * 5)
        } else {
            (reg::SQR1, (p - 12) * 5)
        };
        ((self.regs[o as usize / 4] >> shift) & 31) as u8
    }
    fn sample_cycles(&self) -> u64 {
        let ch = self.selected_channel() as u32;
        if ch >= 19 {
            return SMP[0];
        }
        let (o, shift) = if ch < 10 {
            (reg::SMPR2, ch * 3)
        } else {
            (reg::SMPR1, (ch - 10) * 3)
        };
        SMP[((self.regs[o as usize / 4] >> shift) & 7) as usize]
    }
    fn begin(&mut self) {
        // RM0383 §11: channel, SMP and RES are latched at conversion start.
        // SWSTART also restarts our ADCCLK phase; prescaler synchronisation
        // delay in hardware is intentionally not modelled.
        self.running = true;
        self.sampled = None;
        self.active_channel = self.selected_channel();
        self.active_bits = [12, 10, 8, 6][((self.regs[1] >> 24) & 3) as usize];
        self.sample_remaining = self.sample_cycles();
        self.remaining = self.sample_remaining + self.active_bits as u64;
        self.regs[0] |= if self.injected { bit::JSTRT } else { bit::STRT };
        self.regs[2] &= !bit::SWSTART;
    }
    pub fn set_clock_enabled(&mut self, enabled: bool, now: Tick) {
        self.clock_enabled = enabled;
        self.last_tick = now;
    }
    pub(crate) fn overclocked(&self, hclk: u32) -> bool {
        self.clock_enabled
            && self.regs[2] & bit::ADON != 0
            && u64::from(hclk) > 36_000_000 * self.clock_div
    }
    pub fn set_clock(&mut self, apb_div: u64, now: Tick) {
        self.advance(now, |_| 0, |_| {});
        let divider = apb_div * (2 + 2 * ((self.ccr >> 16) & 3) as u64);
        if divider != self.clock_div {
            self.clock_div = divider;
            self.phase = 0;
        }
    }
    pub fn write(
        &mut self,
        offset: u32,
        value: u32,
        lanes: u32,
        now: Tick,
    ) -> Option<&'static str> {
        self.write_with_tim8(offset, value, lanes, now, false)
    }
    pub(crate) fn write_with_tim8(
        &mut self,
        offset: u32,
        value: u32,
        lanes: u32,
        now: Tick,
        has_tim8: bool,
    ) -> Option<&'static str> {
        if offset == reg::CSR || offset == reg::DR || (0x3c..=0x48).contains(&offset) {
            return None;
        }
        if offset == reg::CCR {
            let mask = if has_tim8 { 0x00c3_ef1f } else { 0x00c3_ef00 };
            let ccr = merge(self.ccr, value, lanes, mask) & mask;
            if ccr & 31 != 0 && !matches!(ccr & 15, 1 | 2 | 5 | 6 | 7 | 9) {
                return Some("unsupported: reserved ADC multimode");
            }
            if ccr & 31 != 0 && ccr >> 14 & 3 == 1 && ccr & 16 == 0 {
                return Some("unsupported: dual ADC DMA mode 1");
            }
            if (ccr ^ self.ccr) & 31 != 0 {
                self.skip_injected = false;
            }
            self.ccr = ccr;
            return None;
        }
        if offset > reg::DR {
            return None;
        }
        let i = offset as usize / 4;
        if i == 0 {
            self.regs[0] &= value | !lanes;
            return None;
        }
        let new = merge(self.regs[i], value, lanes, MASKS[i]) & MASKS[i];
        if i == 1 && (new & (1 << 10 | 1 << 11 | 1 << 12)).count_ones() > 1 {
            return Some("unsupported: ADC automatic injection or conflicting discontinuous modes");
        }
        let cr1 = if i == 1 { new } else { self.regs[1] };
        let cr2 = if i == 2 { new } else { self.regs[2] };
        if cr1 & (1 << 10) != 0 && cr2 & (3 << 20 | bit::JSWSTART) != 0 {
            return Some("unsupported: ADC automatic injection with injected trigger");
        }
        if i == 2 && !has_tim8 && new & (3 << 20) != 0 && matches!(new >> 16 & 15, 12..=14) {
            return Some("unsupported: ADC reserved injected trigger");
        }
        if i == 2 && new & (3 << 28) != 0 && !has_tim8 && matches!(new >> 24 & 15, 13 | 14) {
            return Some("unsupported: ADC TIM8 or reserved EXTSEL");
        }
        if (i == 1 && new & (1 << 11) != 0 && self.regs[2] & bit::CONT != 0)
            || (i == 2 && new & bit::CONT != 0 && self.regs[1] & (1 << 11) != 0)
        {
            return Some("unsupported: ADC continuous and discontinuous modes together");
        }
        if i == 2 {
            let old = self.regs[2];
            self.regs[2] = new & !bit::JSWSTART;
            if old & bit::DMA == 0 && new & bit::DMA != 0 {
                self.dma_stopped = false;
            }
            if new & bit::ADON == 0 {
                // Power-down abandons the partial regular sequence.
                self.running = false;
                self.injected = false;
                self.resume_regular = false;
                self.injected_rank = 0;
                self.position = 0;
                self.subgroup_remaining = 0;
                self.remaining = 0;
                self.sampled = None;
                self.dma_pending = false;
            } else if new & bit::SWSTART != 0 && old & bit::ADON != 0 {
                self.dma_pending = false;
                self.regs[0] &= !bit::OVR;
                self.start_regular(now);
            } else {
                self.regs[2] &= !bit::SWSTART;
            }
            if new & old & bit::ADON != 0 && new & bit::JSWSTART != 0 {
                self.start_injected(now);
            }
        } else {
            let changed = self.regs[i] != new;
            self.regs[i] = new;
            // RM0383 §11.3.3: a change resets the conversion and starts the new group.
            match offset {
                reg::SQR1 | reg::SQR2 | reg::SQR3 if changed || !self.running => {
                    self.position = 0;
                    if self.running {
                        self.subgroup_remaining = self.subgroup();
                        if !self.injected {
                            self.restart(now);
                        }
                    }
                }
                reg::JSQR if changed => {
                    self.injected_rank = 0;
                    if self.injected {
                        self.restart(now);
                    }
                }
                _ => {}
            }
        }
        None
    }
    pub(crate) fn trigger(&self) -> Option<Source> {
        let cr = self.regs[2];
        if self.clock_enabled && cr & bit::ADON != 0 && cr & (3 << 28) != 0 {
            source(cr)
        } else {
            None
        }
    }
    pub(crate) fn injected_trigger(&self) -> Option<Source> {
        use Source::*;
        let cr = self.regs[2];
        if !self.clock_enabled || cr & bit::ADON == 0 || cr & (3 << 20) == 0 {
            return None;
        }
        // The EXTI15 edge is sampled directly by the GPIO path.
        Some(match cr >> 16 & 15 {
            0 => Cc(0, 3),
            1 => Trgo(0),
            2 => Cc(1, 0),
            3 => Trgo(1),
            4 => Cc(2, 1),
            5 => Cc(2, 3),
            n @ 6..=8 => Cc(3, n as usize - 6),
            9 => Trgo(3),
            10 => Cc(4, 3),
            11 => Trgo(4),
            n @ 12..=14 => Cc(crate::tim::TimId::Eight.index(), n as usize - 11),
            _ => return None,
        })
    }
    pub(crate) fn inject_edge(&mut self, edges: u32, now: Tick) -> bool {
        if edges & (self.regs[2] >> 20 & 3) == 0 || self.injected {
            return false;
        }
        self.start_injected(now);
        true
    }
    pub(crate) fn watches_exti15(&self) -> bool {
        self.clock_enabled
            && self.regs[2] & bit::ADON != 0
            && self.regs[2] >> 16 & 15 == 15
            && self.regs[2] & (3 << 20) != 0
    }
    pub(crate) fn exti15(&mut self, edges: u32, now: Tick) -> bool {
        self.watches_exti15() && self.inject_edge(edges, now)
    }
    fn start_injected(&mut self, now: Tick) {
        if self.injected {
            return;
        }
        self.starts |= 2;
        if self.skip_injected {
            return;
        }
        self.resume_regular = self.running;
        self.injected = true;
        self.last_tick = now;
        self.phase = 0;
        self.begin();
    }
    pub(crate) fn external(&mut self, edges: u32, now: Tick) -> bool {
        // RM0390 §13.8.1: an overrun with DMA ignores triggers until OVR is cleared.
        let overrun = self.regs[0] & bit::OVR != 0 && self.regs[2] & bit::DMA != 0;
        if (self.running && !self.injected) || overrun || edges & (self.regs[2] >> 28) == 0 {
            return false;
        }
        self.start_regular(now);
        true
    }
    fn start_regular(&mut self, now: Tick) {
        if self.injected && self.resume_regular {
            return;
        }
        self.starts |= 1;
        if self.regs[1] & (1 << 11) == 0 {
            self.position = 0;
        }
        self.subgroup_remaining = self.subgroup();
        if self.injected {
            self.resume_regular = true;
            self.regs[2] &= !bit::SWSTART;
            return;
        }
        self.restart(now);
    }
    fn subgroup(&self) -> u8 {
        if self.regs[1] & (1 << 11) != 0 {
            ((self.regs[1] >> 13) & 7) as u8 + 1
        } else {
            0
        }
    }
    fn restart(&mut self, now: Tick) {
        self.phase = 0;
        self.last_tick = now;
        self.begin();
    }
    /// The common data register lost a result. Its converters stop their regular group
    /// (RM0390 §13.8.1), and the one that converted it reports the overrun.
    pub(crate) fn overrun(&mut self, lost: bool) {
        if lost {
            self.regs[0] |= bit::OVR;
        }
        if self.injected {
            self.resume_regular = false;
        } else {
            self.running = false;
        }
    }
    pub fn advance<F, G>(&mut self, now: Tick, mut voltage: F, mut completed: G)
    where
        F: FnMut(u8) -> u32,
        G: FnMut(&mut Self),
    {
        if now <= self.last_tick {
            return;
        }
        if !self.running || !self.clock_enabled {
            self.last_tick = now;
            return;
        }
        while self.running && self.last_tick < now {
            let delta = now.0 - self.last_tick.0;
            let cycles = (delta + self.phase) / self.clock_div;
            if cycles == 0 {
                self.phase += delta;
                self.last_tick = now;
                break;
            }
            let step = cycles.min(self.remaining).min(if self.sampled.is_none() {
                self.sample_remaining
            } else {
                u64::MAX
            });
            let ticks = step * self.clock_div - self.phase;
            self.last_tick = Tick(self.last_tick.0 + ticks);
            self.phase = 0;
            self.remaining -= step;
            if self.sampled.is_none() {
                self.sample_remaining -= step;
                if self.sample_remaining == 0 {
                    let mv = voltage(self.active_channel).min(self.vref_mv);
                    self.sampled = Some(
                        ((mv as u64 * 4095 + self.vref_mv as u64 / 2) / self.vref_mv as u64) as u16,
                    );
                }
            }
            if self.remaining == 0 {
                self.complete();
                completed(self);
            }
        }
    }
    fn complete(&mut self) {
        let raw = self.sampled.unwrap_or(0) as u32;
        let cr1 = self.regs[1];
        let cr2 = self.regs[2];
        let bits = self.active_bits as u32;
        let result = raw >> (12 - bits);
        // RM0383 §11.3.7 compares watchdog thresholds on the 12-bit scale.
        if cr1 & (if self.injected { 1 << 22 } else { 1 << 23 }) != 0
            && (cr1 & (1 << 9) == 0 || (cr1 & 31) == self.active_channel as u32)
            && ((result << (12 - bits)) < self.regs[reg::LTR as usize / 4]
                || (result << (12 - bits)) > self.regs[reg::HTR as usize / 4])
        {
            self.regs[0] |= bit::AWD;
        }
        // RM0383 figures 35–37 reserve the sign bit for injected results.
        let width = if bits == 6 { 8 } else { 16 };
        let shift = if cr2 & bit::ALIGN != 0 {
            width - bits - u32::from(self.injected)
        } else {
            0
        };
        if self.injected {
            let rank = usize::from(self.injected_rank);
            self.regs[15 + rank] = (result.wrapping_sub(self.regs[5 + rank]) << shift) & 0xffff;
            if u32::from(self.injected_rank) == self.regs[14] >> 20 || cr1 & 256 == 0 {
                self.regs[0] |= bit::JEOC;
                self.injected_rank = 0;
            } else {
                self.injected_rank += 1;
                if cr1 & (1 << 12) == 0 {
                    self.begin();
                    return;
                }
            }
            self.injected = false;
            self.running = std::mem::take(&mut self.resume_regular);
            if self.running {
                self.begin();
            }
            return;
        }
        self.regs[19] = result << shift;
        let end = self.position as u32 >= (self.regs[reg::SQR1 as usize / 4] >> 20) & 15
            || cr1 & (1 << 8) == 0;
        let ovr = if cr2 & bit::DMA != 0 {
            self.dma_pending && !self.dma_stopped
        } else {
            cr2 & bit::EOCS != 0 && self.regs[0] & bit::EOC != 0
        };
        if self.subgroup_remaining != 0 {
            self.subgroup_remaining -= 1;
        }
        // RM0383 §11.3.10: with EOCS=0, the last conversion of each
        // discontinuous subgroup signals its end, including a short tail.
        let subgroup_end = cr1 & (1 << 11) != 0 && self.subgroup_remaining == 0;
        if cr2 & bit::EOCS != 0 || end || subgroup_end {
            self.regs[0] |= bit::EOC;
        }
        if ovr {
            self.regs[0] |= bit::OVR;
            self.running = false;
            self.dma_pending = false;
            return;
        }
        self.dma_pending = cr2 & bit::DMA != 0 && !self.dma_stopped;
        if end {
            self.position = 0;
            if cr1 & (1 << 10) != 0 {
                self.running = cr2 & bit::CONT != 0;
                self.start_injected(self.last_tick);
                return;
            }
            if cr2 & bit::CONT == 0 {
                self.running = false;
                return;
            }
        } else {
            self.position += 1;
        }
        if subgroup_end {
            self.running = false;
            return;
        }
        self.begin();
    }
}
impl Default for Adc {
    fn default() -> Self {
        Self::new()
    }
}
