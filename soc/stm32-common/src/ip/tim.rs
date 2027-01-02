//! ST general-purpose and advanced timer engine (RM0383 §12–14); instance differences
//! come only from the SoC's `TimCapabilities` table.
use crate::ip::merge;
use mimop::time::Tick;
mod capture;
mod direction;
/// Timer DMA sources and pulse latches.
pub mod dma_request;
mod extended;
pub use dma_request::TimDmaRequests;
mod output;
pub mod signal;
pub mod trgo;

/// Poll deadline arithmetic exceeded the virtual tick range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DeadlineOverflow;

/// Timer register offsets.
pub mod reg {
    /// CR1 register offset.
    pub const CR1: u32 = 0;
    /// CR2 register offset.
    pub const CR2: u32 = 4;
    /// SMCR register offset.
    pub const SMCR: u32 = 8;
    /// DIER register offset.
    pub const DIER: u32 = 12;
    /// SR register offset.
    pub const SR: u32 = 16;
    /// EGR register offset.
    pub const EGR: u32 = 20;
    /// CCMR1 register offset.
    pub const CCMR1: u32 = 24;
    /// CCMR2 register offset.
    pub const CCMR2: u32 = 28;
    /// CCER register offset.
    pub const CCER: u32 = 32;
    /// CNT register offset.
    pub const CNT: u32 = 36;
    /// PSC register offset.
    pub const PSC: u32 = 40;
    /// ARR register offset.
    pub const ARR: u32 = 44;
    /// RCR register offset.
    pub const RCR: u32 = 48;
    /// CCR1 register offset.
    pub const CCR1: u32 = 52;
    /// CCR2 register offset.
    pub const CCR2: u32 = 56;
    /// CCR3 register offset.
    pub const CCR3: u32 = 60;
    /// CCR4 register offset.
    pub const CCR4: u32 = 64;
    /// BDTR register offset.
    pub const BDTR: u32 = 68;
    /// DCR register offset.
    pub const DCR: u32 = 72;
    /// DMAR register offset.
    pub const DMAR: u32 = 76;
    /// OR register offset.
    pub const OR: u32 = 80;
    /// Output-only channels.
    pub const CCMR3: u32 = 84;
    /// Channel 5 compare and grouping.
    pub const CCR5: u32 = 88;
    /// Channel 6 compare.
    pub const CCR6: u32 = 92;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// Hardware capabilities of a timer instance.
pub struct TimCapabilities {
    /// Counter width in bits.
    pub counter_bits: u8,
    /// Number of capture and compare channels.
    pub channels: u8,
    /// Whether repetition and break registers are present.
    pub advanced: bool,
    /// Implemented CR1 bits; 0 when the register is absent.
    pub cr1: u32,
    /// Implemented CR2 bits; 0 when the register is absent.
    pub cr2: u32,
    /// Implemented SMCR bits; 0 when the register is absent.
    pub smcr: u32,
    /// Implemented DIER bits; 0 when the register is absent.
    pub dier: u32,
    /// Implemented SR bits; 0 when the register is absent.
    pub sr: u32,
    /// Implemented EGR bits; 0 when the register is absent.
    pub egr: u32,
    /// Implemented CCMR1 bits; 0 when the register is absent.
    pub ccmr1: u32,
    /// Implemented CCMR2 bits; 0 when the register is absent.
    pub ccmr2: u32,
    /// Implemented CCER bits; 0 when the register is absent.
    pub ccer: u32,
    /// Implemented PSC bits; 0 when the register is absent.
    pub psc: u32,
    /// Implemented RCR bits; 0 when the register is absent.
    pub rcr: u32,
    /// Implemented BDTR bits; 0 when the register is absent.
    pub bdtr: u32,
    /// Implemented DCR bits; 0 when the register is absent.
    pub dcr: u32,
    /// Implemented DMAR bits; 0 when the register is absent.
    pub dmar: u32,
    /// Implemented OR bits; 0 when the register is absent.
    pub or: u32,
}
impl TimCapabilities {
    const fn width(self) -> u32 {
        if self.counter_bits == 32 {
            u32::MAX
        } else {
            0xffff
        }
    }
}

/// Instance data required by the timer engine.
pub trait TimInstance:
    Copy + Eq + core::fmt::Debug + serde::Serialize + serde::de::DeserializeOwned
{
    /// Advanced instances in this family implement CCMR3.
    const EXTENDED_OUTPUTS: bool = false;
    /// Master index and whether ITR selects OC1 instead of TRGO.
    fn itr(self, _ts: usize) -> Option<(usize, bool)> {
        None
    }
    /// True when TS and the option register select the connected USB FS controller.
    fn usb_sof(self, _ts: u32, _options: u32) -> bool {
        false
    }
    /// Whether `ts` selects the start of cycle of a time-triggered CAN controller.
    fn can_cycle(self, _ts: u32) -> bool {
        false
    }
    /// Whether the SoC delivers pulses on this TISEL selection itself.
    fn internal_input(self, _channel: usize, _select: u32) -> bool {
        false
    }
    /// An option register can disconnect a timer master even without a replacement signal.
    fn unconnected_itr(self, _ts: u32, _options: u32) -> bool {
        false
    }
    /// Bonded trigger from a peripheral without an event producer.
    fn dormant_trigger(self, _ts: u32) -> bool {
        false
    }
    /// The [`signal`] bits that TI1 to TI4 (0..4), ETR (4) or OCREF_CLR (5) combines.
    /// `option` is OR or OR1 and `select` the TISEL or ETRSEL field. Zero is reserved.
    fn signals(self, input: usize, _option: u32, select: u32) -> u32 {
        if input < 5 && select == 0 {
            signal::PAD
        } else {
            0
        }
    }
    /// Timer and channel whose input pad also feeds `channel` of this timer.
    fn linked_input(self, _channel: usize, _option: u32, _select: u32) -> Option<(usize, usize)> {
        None
    }
    /// Alternate input register masks (AF1/AF2/TISEL or OR2/OR3).
    fn route_mask(self, _offset: u32) -> u32 {
        0
    }
    /// Static capability table of this instance.
    fn capabilities(self) -> TimCapabilities;
    /// Only integrations that consume request pulses may enable UDE/CCxDE.
    fn dma_supported(self) -> bool {
        false
    }
    /// RM0008 reverses the single-input encoder mode assignments.
    fn reversed_encoder_modes(self) -> bool {
        false
    }
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// Timer register and counter state.
pub struct Tim<I> {
    id: I,
    regs: [u32; 21],
    active_psc: u32,
    active_arr: u32,
    active_ccr: [u32; 4],
    psc_phase: u64,
    hclk_phase: u64,
    anchor: Tick,
    divider: u64,
    // Kernel clocks per `divider` ticks. hclk_phase counts their fractions.
    multiplier: u64,
    enabled: bool,
    repetition: u32,
    ocref: [bool; 4],
    #[serde(skip)]
    stateful_ocref_mask: u8,
    #[serde(skip)]
    advanced: bool,
    #[serde(skip)]
    extra_channels: bool,
    /// Channels in output mode (CCxS=00); only these own a compare shadow.
    #[serde(skip)]
    compare_mask: u8,
    #[serde(skip)]
    input_mask: u8,
    ti_levels: [bool; 4],
    filter_due: Option<Box<[u64; 7]>>,
    bridge: Option<Box<output::Bridge>>,
    ic_prescaler: [u8; 4],
}
impl<I: TimInstance> Tim<I> {
    /// SoC integration: verify restored identity, counter widths, and cached phases before use.
    pub fn valid_saved_state(&self, expected: I) -> bool {
        self.id == expected
            && self.divider != 0
            && self.multiplier != 0
            && self.hclk_phase < self.divider
            && self.psc_phase <= self.active_psc as u64
            && self.active_arr <= self.id.capabilities().width()
            && self
                .active_ccr
                .iter()
                .all(|&c| c <= self.id.capabilities().width())
            && self.ic_prescaler.iter().all(|&count| count < 8)
    }
    /// Create a reset timer.
    pub fn new(id: I) -> Self {
        let mut regs = [0; 21];
        let active_arr = id.capabilities().width();
        regs[reg::ARR as usize / 4] = active_arr;
        Self {
            id,
            regs,
            active_psc: 0,
            active_arr,
            active_ccr: [0; 4],
            psc_phase: 0,
            hclk_phase: 0,
            anchor: Tick(0),
            divider: 1,
            multiplier: 1,
            enabled: false,
            repetition: 0,
            ocref: [false; 4],
            stateful_ocref_mask: 0,
            advanced: id.capabilities().advanced,
            extra_channels: id.capabilities().cr2 & (15 << 20) != 0,
            compare_mask: (1 << id.capabilities().channels as usize) - 1,
            input_mask: 0,
            ti_levels: [false; 4],
            filter_due: None,
            bridge: None,
            ic_prescaler: [0; 4],
        }
    }
    /// RM0390 specifies a zero reload value on the F446.
    pub fn zero_reset_reload(&mut self) {
        self.set(reg::ARR, 0);
        self.active_arr = 0;
    }
    /// Reset timer registers at the given tick.
    pub fn reset(&mut self, now: Tick) {
        let id = self.id;
        let (multiplier, divider) = (self.multiplier, self.divider);
        *self = Self::new(id);
        self.anchor = now;
        (self.multiplier, self.divider) = (multiplier, divider);
    }
    fn mask(&self, offset: u32) -> u32 {
        let caps = self.id.capabilities();
        match offset {
            reg::CR1 => caps.cr1,
            reg::CR2 => caps.cr2,
            reg::SMCR => caps.smcr,
            reg::DIER => caps.dier,
            reg::SR => caps.sr,
            reg::EGR => caps.egr,
            reg::CCMR1 => caps.ccmr1,
            reg::CCMR2 => caps.ccmr2,
            reg::CCER => caps.ccer,
            reg::CNT | reg::ARR | reg::CCR1 | reg::CCR2 | reg::CCR3 | reg::CCR4 => {
                if offset >= reg::CCR1 && (offset - reg::CCR1) / 4 >= caps.channels as u32 {
                    0
                } else {
                    caps.width()
                }
            }
            reg::PSC => caps.psc,
            reg::RCR => caps.rcr,
            reg::BDTR => caps.bdtr,
            reg::DCR => caps.dcr,
            reg::DMAR => caps.dmar,
            reg::OR => caps.or,
            reg::CCMR3 if self.six_channels() => 0x0101_fcfc,
            reg::CCR5 if self.six_channels() => 0xe000_ffff,
            reg::CCR6 if self.six_channels() => 0xffff,
            _ => 0,
        }
    }
    /// RM0383 §§13.4.17–18. DMAR transfers walk 32-bit register slots
    /// regardless of the data width selected by the DMA channel.
    pub fn dma_window(&self, base: u32) -> (u32, u32) {
        let dcr = self.get(reg::DCR);
        (base + 4 * (dcr & 31), 1 + (dcr >> 8 & 31))
    }
    /// Writable bits at a register offset.
    pub fn writable_mask(&self, offset: u32) -> u32 {
        self.mask(offset)
    }
    fn idx(offset: u32) -> usize {
        (offset / 4) as usize
    }
    fn get(&self, offset: u32) -> u32 {
        self.regs[Self::idx(offset)]
    }
    fn set(&mut self, offset: u32, value: u32) {
        self.regs[Self::idx(offset)] = value;
    }
    /// Read a timer register at the given tick.
    pub fn read(&mut self, offset: u32, now: Tick) -> u32 {
        self.read_with_change(offset, now).0
    }
    /// Read and report whether synchronization changed deadline or interrupt state.
    pub fn read_with_change(&mut self, offset: u32, now: Tick) -> (u32, bool) {
        let changed = self.sync(now);
        // Polling control and status never acknowledges a capture or reads a routed input.
        if matches!(offset, reg::CR1 | reg::SR) {
            return (self.get(offset), changed);
        }
        let value = self.peek(offset);
        let cleared = if self.input_mask != 0
            && (reg::CCR1..=reg::CCR4).contains(&offset)
            && offset.is_multiple_of(4)
        {
            let ch = ((offset - reg::CCR1) / 4) as usize;
            if self.input_mask & (1 << ch) != 0 {
                let flag = 1 << (ch + 1);
                let pending = self.get(reg::SR) & flag != 0;
                self.set(reg::SR, self.get(reg::SR) & !flag);
                pending
            } else {
                false
            }
        } else {
            false
        };
        (value, changed || cleared)
    }
    /// Read a timer register without advancing time.
    pub fn peek(&self, offset: u32) -> u32 {
        if matches!(offset, 0x60 | 0x64 | 0x68) {
            return self.route_register(offset) & self.id.route_mask(offset);
        }
        if offset == reg::CCMR3 {
            return self.extra().mode;
        }
        if matches!(offset, reg::CCR5 | reg::CCR6) {
            return self.extra().programmed[((offset - reg::CCR5) / 4) as usize];
        }
        if offset == reg::CNT && self.get(reg::CR1) & 0x800 != 0 {
            (self.get(reg::CNT) & 0x7fff_ffff) | (self.get(reg::SR) << 31)
        } else if offset != reg::EGR && offset <= reg::OR && self.mask(offset) != 0 {
            self.get(offset)
        } else {
            0
        }
    }
    /// Preserve both divider phases across a stopped HCLK interval.
    pub fn resume_clock(&mut self, now: Tick) {
        if let Some(dead) = self.bridge.as_mut() {
            for d in dead.until.iter_mut().filter(|d| **d > self.anchor.0) {
                *d = d.saturating_add(now.0.saturating_sub(self.anchor.0));
            }
        }
        if let Some(due) = self.filter_due.as_mut() {
            for d in due.iter_mut().filter(|d| **d != 0) {
                *d = d.saturating_add(now.0.saturating_sub(self.anchor.0));
            }
        }
        self.anchor = now;
    }
    /// Set the timer kernel clock gate and HCLK divider.
    pub fn set_clock(&mut self, enabled: bool, divider: u64, now: Tick) {
        self.set_kernel_clock(enabled, (1, divider), now);
    }
    /// Set a kernel clock of `ratio.0` cycles in `ratio.1` CPU ticks. It may outrun the CPU.
    pub fn set_kernel_clock(&mut self, enabled: bool, ratio: (u64, u64), now: Tick) {
        self.sync(now);
        let ratio = (ratio.0.max(1), ratio.1.max(1));
        if self.enabled != enabled || (self.multiplier, self.divider) != ratio {
            self.hclk_phase = 0;
        }
        self.enabled = enabled;
        (self.multiplier, self.divider) = ratio;
    }
    /// Ticks until `clocks` more kernel cycles have passed.
    #[inline]
    fn ticks(&self, clocks: u64) -> u64 {
        let scaled = clocks * self.divider - self.hclk_phase;
        if self.multiplier == 1 {
            scaled
        } else {
            scaled.div_ceil(self.multiplier)
        }
    }
    fn update(&mut self, software: bool) {
        if self.get(reg::CR1) & 2 != 0 {
            return;
        }
        if !software && self.advanced && self.repetition > 0 {
            self.repetition -= 1;
            return;
        }
        self.active_psc = self.get(reg::PSC);
        self.active_arr = self.get(reg::ARR);
        for i in 0..self.id.capabilities().channels as usize {
            let ccmr = self.get(if i < 2 { reg::CCMR1 } else { reg::CCMR2 });
            if ccmr >> ((i % 2) * 8) & 3 == 0 {
                self.active_ccr[i] = self.get(reg::CCR1 + i as u32 * 4);
            }
        }
        self.repetition = self.get(reg::RCR);
        let hold = self.reference_clear();
        if let Some(b) = self.bridge.as_mut() {
            b.extra.active = b.extra.programmed;
            b.triggered = false;
            b.forced = 0;
            if !hold {
                b.cleared = 0;
            }
        }
        if self.advanced && self.get(reg::BDTR) & (1 << 14) != 0 && !self.broken() {
            self.set(reg::BDTR, self.get(reg::BDTR) | (1 << 15));
        }
        if !software || self.get(reg::CR1) & 4 == 0 {
            self.set(reg::SR, self.get(reg::SR) | 1);
        }
        if !software && self.get(reg::CR1) & 8 != 0 {
            self.set(reg::CR1, self.get(reg::CR1) & !1);
        }
    }
    fn steps_to_update(&self) -> u64 {
        let cnt = self.get(reg::CNT) as u64;
        let arr = self.active_arr as u64;
        if self.get(reg::CR1) & 0x70 != 0 {
            let span = arr + u64::from(self.get(reg::CR1) & 0x60 == 0);
            return self.boundary()
                + if self.get(reg::CR1) & 2 == 0 {
                    span * u64::from(self.repetition)
                } else {
                    0
                };
        }
        let first = if cnt > arr {
            self.id.capabilities().width() as u64 - cnt + 1 + arr + 1
        } else {
            arr - cnt + 1
        };
        first
            + if self.get(reg::CR1) & 2 == 0 {
                self.repetition as u64 * (arr + 1)
            } else {
                0
            }
    }
    fn steps_to_compare(&self, channel: usize) -> Option<u64> {
        if self.input_mask & (1 << channel) != 0 {
            return None;
        }
        let cnt = self.get(reg::CNT) as u64;
        let arr = self.active_arr as u64;
        if self.get(reg::CR1) & 0x70 != 0 {
            return self.directional_compare(channel);
        }
        let c = self.compare_value(channel) as u64;
        if cnt > arr {
            if c > cnt {
                Some(c - cnt)
            } else if c <= arr {
                Some(self.id.capabilities().width() as u64 - cnt + 1 + c)
            } else {
                Some(self.id.capabilities().width() as u64 - cnt + 1 + arr + 1)
            }
        } else if c <= arr {
            Some(if c > cnt { c - cnt } else { arr - cnt + 1 + c })
        } else {
            Some(arr - cnt + 1)
        }
    }
    fn preload_pending(&self) -> bool {
        self.get(reg::CR1) & 2 == 0
            && (self
                .bridge
                .as_ref()
                .is_some_and(|b| b.extra.programmed != b.extra.active)
                || self.active_psc != self.get(reg::PSC)
                || self.active_arr != self.get(reg::ARR)
                || (0..self.id.capabilities().channels as usize).any(|i| {
                    self.active_ccr[i] != self.get(reg::CCR1 + i as u32 * 4)
                        && self.input_mask & (1 << i) == 0
                }))
    }
    fn advance_steps(&mut self, mut steps: u64) {
        if self.get(reg::CR1) & 0x70 != 0 {
            return self.advance_directional(steps);
        }
        // A null shadow ARR blocks the counter (RM0383 TIMx_ARR), also after an
        // update inside this loop loads one.
        while steps > 0 && self.get(reg::CR1) & 1 != 0 && self.active_arr != 0 {
            let cnt = self.get(reg::CNT) as u64;
            let arr = self.active_arr as u64;
            let period = arr + 1;
            if cnt == 0
                && steps >= period
                && self.get(reg::CR1) & 8 == 0
                && (self.get(reg::CR1) & 2 != 0 || !self.preload_pending())
            {
                let cycles = steps / period;
                steps -= cycles * period;
                if self.six_channels() {
                    for ch in 4..6 {
                        self.extra_hits(
                            ch,
                            if self.compare_value(ch) <= self.active_arr {
                                cycles
                            } else {
                                0
                            },
                            true,
                        );
                    }
                }
                if self.get(reg::CR1) & 2 == 0 && cycles <= u64::from(self.repetition) {
                    self.repetition -= cycles as u32;
                } else if self.get(reg::CR1) & 2 == 0 {
                    let rest = cycles - u64::from(self.repetition) - 1;
                    let reload = self.get(reg::RCR);
                    self.repetition = reload - (rest % (u64::from(reload) + 1)) as u32;
                    self.set(reg::SR, self.get(reg::SR) | 1);
                    let hold = self.reference_clear();
                    if let Some(b) = self.bridge.as_mut() {
                        b.extra.active = b.extra.programmed;
                        b.triggered = false;
                        b.forced = 0;
                        if !hold {
                            b.cleared = 0;
                        }
                    }
                    if self.get(reg::BDTR) & 0x4000 != 0 && !self.broken() {
                        self.set(reg::BDTR, self.get(reg::BDTR) | 0x8000);
                    }
                }
                for i in 0..self.id.capabilities().channels as usize {
                    let mode = self.get(if i < 2 { reg::CCMR1 } else { reg::CCMR2 });
                    if mode >> ((i % 2) * 8) & 3 == 0 {
                        self.set(reg::SR, self.get(reg::SR) | (1 << (i + 1)));
                        if self.active_ccr[i] as u64 <= arr
                            && self.stateful_ocref_mask & (1 << i) != 0
                        {
                            match self.channel_mode(i) {
                                3 if cycles & 1 != 0 => self.ocref[i] = !self.ocref[i],
                                1 => self.ocref[i] = true,
                                2 => self.ocref[i] = false,
                                _ => {}
                            }
                        }
                    }
                }
                continue;
            }
            let above_arr = cnt > arr;
            let to_wrap = if above_arr {
                self.id.capabilities().width() as u64 - cnt + 1
            } else {
                arr - cnt + 1
            };
            let take = steps.min(to_wrap);
            if self.six_channels() {
                for ch in 4..6 {
                    let c = u64::from(self.compare_value(ch));
                    if cnt < c && c <= cnt + take {
                        self.extra_hits(ch, 1, true);
                    }
                }
            }
            for i in 0..self.id.capabilities().channels as usize {
                let c = self.active_ccr[i] as u64;
                let mode = self.get(if i < 2 { reg::CCMR1 } else { reg::CCMR2 });
                if mode >> ((i % 2) * 8) & 3 == 0
                    && c <= if above_arr {
                        self.id.capabilities().width() as u64
                    } else {
                        arr
                    }
                    && c > cnt
                    && c <= cnt + take
                {
                    self.set(reg::SR, self.get(reg::SR) | (1 << (i + 1)));
                    if self.stateful_ocref_mask & (1 << i) != 0 {
                        self.compare_reference(i);
                    }
                }
            }
            steps -= take;
            if take == to_wrap {
                self.set(reg::CNT, 0);
                if !above_arr {
                    self.update(false);
                }
                if self.six_channels() {
                    for ch in 4..6 {
                        let c = self.compare_value(ch);
                        if c == 0 || !above_arr && c > self.active_arr {
                            self.extra_hits(ch, u64::from(c == 0), true);
                        }
                    }
                }
                for i in 0..self.id.capabilities().channels as usize {
                    let mode = self.get(if i < 2 { reg::CCMR1 } else { reg::CCMR2 });
                    if (self.active_ccr[i] == 0
                        || !above_arr && self.active_ccr[i] > self.active_arr)
                        && mode >> ((i % 2) * 8) & 3 == 0
                    {
                        self.set(reg::SR, self.get(reg::SR) | (1 << (i + 1)));
                        if self.active_ccr[i] == 0 && self.stateful_ocref_mask & (1 << i) != 0 {
                            self.compare_reference(i);
                        }
                    }
                }
            } else {
                self.set(reg::CNT, (cnt + take) as u32);
            }
        }
    }
    /// Advance timer state through the given tick.
    #[inline]
    pub fn sync(&mut self, now: Tick) -> bool {
        if now <= self.anchor {
            return false;
        }
        if !self.enabled
            || (self.get(reg::CR1) & 1 == 0 && self.filter_due.is_none() && self.bridge.is_none())
        {
            self.resume_clock(now);
            return false;
        }
        if self.filter_due.is_some() {
            return self.sync_filtered(now);
        }
        self.sync_counter(now)
    }
    fn sync_counter(&mut self, now: Tick) -> bool {
        if self.get(reg::BDTR) & 255 != 0 && self.output_enables() & 0x444 != 0 && self.anchor < now
        {
            return self.advance_bridge(now);
        }
        self.advance_counter(now)
    }
    fn advance_counter(&mut self, now: Tick) -> bool {
        if now <= self.anchor {
            return false;
        }
        let dt = now.0 - self.anchor.0;
        self.anchor = now;
        if !self.enabled || self.get(reg::CR1) & 1 == 0 || !self.internal_clock() {
            return false;
        }
        // RM0383 TIMx_ARR: a null active ARR blocks counting, including pending ARPE preloads.
        if self.active_arr == 0 {
            return false;
        }
        let clocks = self.hclk_phase + dt * self.multiplier;
        let kernel = clocks / self.divider;
        self.hclk_phase = clocks % self.divider;
        // A span before the next overflow cannot transfer any preloads.
        if self.get(reg::CR1) & 0x70 == 0 && self.stateful_ocref_mask == 0 && !self.six_channels() {
            let total = self.psc_phase + kernel;
            let divisor = u64::from(self.active_psc) + 1;
            let steps = total / divisor;
            let cnt = self.get(reg::CNT);
            if cnt <= self.active_arr && steps <= u64::from(self.active_arr - cnt) {
                self.psc_phase = total % divisor;
                if steps == 0 {
                    return false;
                }
                let end = cnt + steps as u32;
                self.set(reg::CNT, end);
                let old = self.get(reg::SR);
                let mut flags = 0;
                for (i, &c) in self.active_ccr.iter().enumerate() {
                    flags |= u32::from(c > cnt && c <= end) << i;
                }
                let sr = old | ((flags & u32::from(self.compare_mask)) << 1);
                self.set(reg::SR, sr);
                return old != sr;
            }
            if cnt <= self.active_arr
                && steps == u64::from(self.active_arr - cnt) + 1
                && self.get(reg::CR1) & 10 == 0
                && self.get(reg::RCR) == 0
                && self.repetition == 0
                && self.get(reg::BDTR) == 0
                && self.input_mask == 0
                && self.active_psc == self.get(reg::PSC)
                && self.get(reg::ARR) != 0
                && self.bridge.is_none()
            {
                let old = self.get(reg::SR);
                let mut flags = 0;
                for i in 0..4 {
                    let c = self.active_ccr[i];
                    let next = self.get(reg::CCR1 + 4 * i as u32);
                    self.active_ccr[i] = next;
                    flags |= u32::from(
                        (c > cnt && c <= self.active_arr) || next == 0 || next > self.get(reg::ARR),
                    ) << i;
                }
                self.psc_phase = total % divisor;
                self.set(reg::CNT, 0);
                let arr = self.get(reg::ARR);
                let sr = old | 1 | ((flags & u32::from(self.compare_mask)) << 1);
                self.set(reg::SR, sr);
                self.active_arr = arr;
                return true;
            }
        }
        let before = self.event_state();
        let prescale = self.active_psc as u64 + 1;
        let to_update = self.steps_to_update();
        let first = to_update * prescale - self.psc_phase;
        // Both preload cases below need the update inside this sync; polling
        // syncs rarely reach it, so test that first.
        let reaches_update = kernel >= first;
        if reaches_update
            && (self.get(reg::ARR) == 0 || self.get(reg::CR1) & 8 != 0)
            && self.get(reg::CR1) & 2 == 0
        {
            // RM0383 TIMx_ARR: clocks after the update loading zero cannot advance the phase.
            self.psc_phase = 0;
            self.hclk_phase = 0;
            self.advance_steps(to_update);
            return self.event_state() != before;
        }
        if reaches_update && self.active_psc != self.get(reg::PSC) {
            self.psc_phase = 0;
            self.advance_steps(to_update);
            if self.get(reg::CR1) & 1 == 0 {
                self.psc_phase = 0;
                return self.event_state() != before;
            }
            let remaining = kernel - first;
            let total = self.psc_phase + remaining;
            let divisor = self.active_psc as u64 + 1;
            self.psc_phase = total % divisor;
            self.advance_steps(total / divisor);
        } else {
            let total = self.psc_phase + kernel;
            self.psc_phase = total % prescale;
            // SR polling usually syncs between prescaled ticks; skip the counter walk then.
            let steps = total / prescale;
            if steps > 0 {
                self.advance_steps(steps);
                if self.get(reg::CR1) & 1 == 0 {
                    self.psc_phase = 0;
                }
            }
        }
        self.event_state() != before
    }
    // Counter and phase advance preserve the absolute deadline before an event.
    fn event_state(&self) -> (u32, u32, u32, u32, [u32; 4], u32) {
        (
            self.get(reg::SR),
            self.get(reg::CR1),
            self.active_psc,
            self.active_arr,
            self.active_ccr,
            self.repetition,
        )
    }
    /// Write a timer register at the given tick.
    pub fn write(
        &mut self,
        offset: u32,
        value: u32,
        lanes: u32,
        now: Tick,
    ) -> Option<&'static str> {
        self.sync(now);
        if matches!(offset, 0x60 | 0x64 | 0x68) {
            return self.write_route(offset, value, lanes);
        }
        if offset > reg::OR && self.mask(offset) != 0 {
            return self.extra_write(offset, value, lanes);
        }
        if offset > reg::OR {
            return None;
        }
        let old = self.get(offset);
        let n = merge(old, value, lanes & !self.locked(offset), self.mask(offset));
        let old_reference: [bool; 4] = if matches!(offset, reg::CCMR1 | reg::CCMR2 | reg::BDTR)
            || self.get(reg::BDTR) & 255 != 0
        {
            std::array::from_fn(|i| self.reference(i))
        } else {
            [false; 4]
        };
        match offset {
            reg::BDTR if self.advanced => {
                self.bridge.get_or_insert_with(Default::default).written = true;
                self.set(offset, n);
                if n & 0xc000000 != 0 {
                    self.disarm_break(1);
                    self.disarm_break(2);
                }
                if old & 0x1000 == 0 && n & 0x1000 != 0 {
                    self.apply_system_break();
                }
                if self.broken() {
                    self.set(offset, self.get(offset) & !0x8000);
                }
            }
            reg::CR2 => {
                if (old ^ n) & 128 != 0 {
                    let b = self.bridge.get_or_insert_with(Default::default);
                    if n & 128 != 0 {
                        b.xor_pads.copy_from_slice(&self.ti_levels[..3]);
                        self.ti_levels[0] ^= self.ti_levels[1] ^ self.ti_levels[2];
                    } else {
                        self.ti_levels[0] = b.xor_pads[0];
                    }
                }
                self.set(offset, n);
                if (old ^ n) & 1 != 0 {
                    self.transfer_controls();
                }
            }
            // A burst through DMAR would address itself.
            reg::DCR if (n & 31..=(n & 31) + (n >> 8 & 31)).contains(&(reg::DMAR / 4)) => {
                return Some("unsupported: TIM DMA burst through DMAR");
            }
            reg::SR => {
                self.set(offset, old & (value | !lanes) | self.held_break_flag());
            }
            reg::EGR => {
                if n & 32 != 0 {
                    self.transfer_controls();
                }
                if n & 0x180 != 0 {
                    if n & 128 != 0 {
                        self.break_request(1);
                    }
                    if n & 256 != 0 {
                        self.break_request(2);
                    }
                    self.set(reg::BDTR, self.get(reg::BDTR) & !0x8000);
                }
                if value & lanes & 1 != 0 {
                    self.psc_phase = 0;
                    self.update(true);
                    let cr = self.get(reg::CR1);
                    if cr & 0x60 != 0 {
                        self.set(reg::CR1, cr & !16);
                    }
                    self.set(reg::CNT, if cr & 0x70 == 16 { self.active_arr } else { 0 });
                }
                for i in 0..self.id.capabilities().channels as usize {
                    if value & lanes & (1 << (i + 1)) != 0 {
                        let ccmr = self.get(if i < 2 { reg::CCMR1 } else { reg::CCMR2 });
                        if ccmr >> ((i % 2) * 8) & 3 != 0 {
                            self.force_capture(i);
                        } else {
                            self.set(reg::SR, self.get(reg::SR) | (1 << (i + 1)));
                        }
                    }
                }
                self.set(
                    reg::SR,
                    self.get(reg::SR) | (value & lanes & self.mask(reg::EGR) & 0x1e0),
                );
            }
            reg::ARR => {
                self.set(offset, n);
                if self.get(reg::CR1) & (1 << 7) == 0 {
                    self.active_arr = n;
                }
            }
            reg::CCR1 | reg::CCR2 | reg::CCR3 | reg::CCR4 => {
                let i = ((offset - reg::CCR1) / 4) as usize;
                let ccmr = self.get(if i < 2 { reg::CCMR1 } else { reg::CCMR2 });
                if ccmr >> ((i % 2) * 8) & 3 != 0 {
                    return None;
                }
                self.set(offset, n);
                if ccmr & (1 << ((i % 2) * 8 + 3)) == 0 {
                    self.active_ccr[i] = n;
                }
                if self.get(reg::BDTR) & 255 == 0 {
                    return None;
                }
            }
            reg::CCMR1 | reg::CCMR2 => {
                self.set(offset, n);
                self.rebuild_ocref_mask();
                for (i, &reference) in old_reference
                    .iter()
                    .enumerate()
                    .take(self.id.capabilities().channels as usize)
                {
                    if (i < 2) == (offset == reg::CCMR1) && self.channel_mode(i) == 0 {
                        self.ocref[i] = reference;
                    }
                    if (i < 2) == (offset == reg::CCMR1)
                        && n & (1 << ((i % 2) * 8 + 3)) == 0
                        && n >> ((i % 2) * 8) & 3 == 0
                    {
                        self.active_ccr[i] = self.get(reg::CCR1 + i as u32 * 4);
                    }
                }
            }
            reg::CNT => {
                self.set(offset, n);
            }
            reg::CR1 => {
                let n = if n & 0x60 != 0 || (1..=3).contains(&self.sms()) {
                    (n & !16) | (old & 16)
                } else {
                    n
                };
                self.set(offset, n);
                if old & 1 == 0 && n & 1 != 0 {
                    self.hclk_phase = 0;
                }
                if old & (1 << 7) != 0 && n & (1 << 7) == 0 {
                    self.active_arr = self.get(reg::ARR);
                }
            }
            reg::CCER => {
                self.set(offset, n);
                for i in 0..self.id.capabilities().channels as usize {
                    if (old ^ n) & (1 << (i * 4)) != 0 {
                        self.ic_prescaler[i] = 0;
                    }
                }
            }
            _ => self.set(offset, n),
        }
        if self.get(reg::BDTR) & 255 != 0 && self.output_enables() & 0x444 != 0 {
            self.bridge_edges(
                old_reference,
                offset == reg::BDTR && old & 0x8000 == 0 || offset == reg::CCER,
            );
        }
        if self.sms() >= 4 && self.ts() < 4 && self.itr().is_none() && !self.external_itr()
            || self.sms() > 8
        {
            return Some("unsupported: TIM slave mode trigger source");
        }
        if offset == reg::SMCR && value & lanes & 0x300000 != 0 && !self.external_itr() {
            return Some("unsupported: TIM extended trigger selection");
        }
        if (1..=3).contains(&self.sms()) && self.mask(reg::CR1) & 16 == 0 {
            return Some("unsupported: TIM encoder on upcounter");
        }
        if !self.id.dma_supported() && offset == reg::DIER && value & lanes & 0x7f00 != 0 {
            return Some("unsupported: TIM DMA request");
        }
        if self.broken() {
            self.set(reg::BDTR, self.get(reg::BDTR) & !0x8000);
        }
        for i in 0..self.id.capabilities().channels as usize {
            let ccmr = self.get(if i < 2 { reg::CCMR1 } else { reg::CCMR2 });
            if self.input_mask & (1 << i) == 0 && matches!(self.channel_mode(i), 10 | 11) {
                return Some("unsupported: TIM reserved OCxM");
            }
            if self.mask(reg::SMCR) & 0x8000 == 0 && ccmr >> ((i % 2) * 8) & 0x83 == 128 {
                return Some("unsupported: TIM output compare clear");
            }
        }
        if matches!(offset, reg::CCMR1 | reg::CCMR2 | reg::SMCR) {
            let clear = self.clear_channels();
            let high = self.reference_clear();
            if let Some(b) = &mut self.bridge {
                b.cleared = if high { clear } else { b.cleared & clear };
            }
        }
        self.capture_unsupported()
    }
    /// Whether any enabled timer interrupt is pending.
    pub fn irq(&self) -> bool {
        self.get(reg::SR) & self.get(reg::DIER) & 0x7f != 0 || self.break_irq()
    }
    fn system_break_flag(&self) -> u32 {
        if self.id.capabilities().sr & 0x2000 != 0 {
            0x2000
        } else {
            128
        }
    }
    /// CSS, and on newer chips the lockable sources. They bypass the filter and
    /// the polarity. BKE gates their effect but not SBIF (RM0444 figure 144).
    pub fn system_break(&mut self, active: bool, now: Tick) {
        if self.bridge.as_ref().is_some_and(|b| b.breaks & 1 != 0) == active {
            return;
        }
        self.sync(now);
        let bridge = self.bridge.get_or_insert_with(Default::default);
        if active {
            bridge.breaks |= 1;
            self.apply_system_break();
        } else {
            bridge.breaks &= !1;
        }
    }
    fn system_break_held(&self) -> bool {
        self.bridge.as_ref().is_some_and(|b| b.breaks & 1 != 0)
    }
    fn apply_system_break(&mut self) {
        self.set(reg::SR, self.get(reg::SR) | self.held_break_flag());
        if self.system_break_held() && self.get(reg::BDTR) & 0x1000 != 0 {
            self.break_request(1);
            self.set(reg::BDTR, self.get(reg::BDTR) & !0x8000);
        }
    }
    /// The flag that the level of the system break keeps set.
    fn held_break_flag(&self) -> u32 {
        let flag = self.system_break_flag();
        if self.system_break_held() && (flag != 128 || self.get(reg::BDTR) & 0x1000 != 0) {
            flag
        } else {
            0
        }
    }
    /// Whether the break interrupt is pending.
    pub fn break_irq(&self) -> bool {
        self.get(reg::SR) & 0x2180 != 0 && self.get(reg::DIER) & 128 != 0
    }
    /// Whether the trigger or commutation interrupt is pending.
    pub fn trigger_commutation_irq(&self) -> bool {
        self.get(reg::SR) & self.get(reg::DIER) & 0x60 != 0
    }
    /// Whether the update interrupt is pending.
    pub fn update_irq(&self) -> bool {
        self.get(reg::SR) & self.get(reg::DIER) & 1 != 0
    }
    /// Whether a compare interrupt is pending.
    pub fn compare_irq(&self) -> bool {
        self.get(reg::SR) & self.get(reg::DIER) & 0x1e != 0
    }
    /// Additional requests use UIF/CCxIF positions and share IRQ timing, including preloads.
    pub fn event_deadline(&self, mask: u32) -> Option<Tick> {
        self.deadline_with(self.get(reg::DIER) | mask)
    }
    /// DMA observes pulses even when an earlier event left SR high. Call at
    /// every event_deadline so multiple periods never coalesce into one pulse.
    pub fn sync_events(&mut self, now: Tick) -> u32 {
        let saved = self.get(reg::SR);
        self.set(reg::SR, 0);
        self.sync(now);
        let flags = self.get(reg::SR);
        self.set(reg::SR, saved | flags);
        flags
    }
    /// Only enabled counters and pending filter transitions need scheduler work.
    #[inline]
    pub fn scheduled(&self) -> bool {
        self.enabled && (self.filter_due.is_some() || self.counting())
    }
    /// Whether the counter advances on the internal clock.
    pub fn counting(&self) -> bool {
        self.enabled && self.get(reg::CR1) & 1 != 0 && self.active_arr != 0 && self.internal_clock()
    }
    /// Tick of the next enabled interrupt or one-pulse stop.
    pub fn next_event(&self) -> Option<Tick> {
        self.deadline_with(self.get(reg::DIER))
    }
    fn deadline_with(&self, dier: u32) -> Option<Tick> {
        let counter = self.counter_event(dier);
        match self.filter_deadline() {
            Some(t) => Some(counter.map_or(t, |c| c.min(t))),
            None => counter,
        }
    }
    fn counter_event(&self, dier: u32) -> Option<Tick> {
        if !self.counting() {
            return None;
        }
        if dier & 0x1e == 0 {
            return if self.get(reg::CR1) & 2 == 0 && (dier & 1 != 0 || self.get(reg::CR1) & 8 != 0)
            {
                self.deadline_for_steps(self.steps_to_update()).ok()
            } else {
                None
            };
        }
        if self.preload_pending() {
            let to_update = self.steps_to_update();
            let due = self.anchor.0
                + self.ticks(to_update * (self.active_psc as u64 + 1) - self.psc_phase);
            let mut early = None;
            for i in 0..self.id.capabilities().channels as usize {
                if dier & (1 << (i + 1)) == 0 {
                    continue;
                }
                if let Some(d) = self.steps_to_compare(i).filter(|&d| d < to_update) {
                    let tick = self.anchor.0
                        + self.ticks(d * (self.active_psc as u64 + 1) - self.psc_phase);
                    early = Some(early.map_or(tick, |v: u64| v.min(tick)));
                }
            }
            if let Some(tick) = early {
                return Some(Tick(tick));
            }
            let mut future = self.clone();
            future.sync(Tick(due));
            if self.get(reg::CR1) & 0x70 != 0
                && (0..4)
                    .any(|i| dier & (2 << i) != 0 && self.steps_to_compare(i) == Some(to_update))
                || dier & 1 != 0
                || self.get(reg::CR1) & 8 != 0
                || (0..self.id.capabilities().channels as usize).any(|i| {
                    dier & (1 << (i + 1)) != 0
                        && (future.active_ccr[i] == 0 || future.active_ccr[i] > future.active_arr)
                        && future.get(if i < 2 { reg::CCMR1 } else { reg::CCMR2 }) >> ((i % 2) * 8)
                            & 3
                            == 0
                })
            {
                return Some(Tick(due));
            }
            // The first update transfers every pending preload, so this recurses at most once.
            return future.counter_event(dier);
        }
        let mut steps =
            if self.get(reg::CR1) & 2 == 0 && (dier & 1 != 0 || self.get(reg::CR1) & 8 != 0) {
                Some(self.steps_to_update())
            } else {
                None
            };
        for i in 0..self.id.capabilities().channels as usize {
            if dier & (1 << (i + 1)) != 0
                && let Some(d) = self.steps_to_compare(i)
            {
                steps = Some(steps.map_or(d, |v| v.min(d)));
            }
        }
        let steps = steps?;
        let clocks = steps * (self.active_psc as u64 + 1) - self.psc_phase;
        Some(Tick(self.anchor.0 + self.ticks(clocks)))
    }

    /// A peripheral trigger observes CC matches independently of DIER and SR.
    pub fn compare_deadline(&self, channel: usize) -> Option<Tick> {
        if self.input_mask & (1 << channel) != 0 {
            return None;
        }
        let flag = 1 << (channel + 1);
        if self.get(reg::CR1) & 8 == 0 {
            return self.counter_event(flag);
        }
        let mut probe = self.clone();
        probe.set(reg::DIER, flag);
        let due = probe.next_event()?;
        // OPM can stop the timer before the selected compare.
        if self.get(reg::CR1) & 8 != 0 {
            probe.set(reg::SR, 0);
            probe.sync(due);
            if probe.get(reg::SR) & flag == 0 {
                return None;
            }
        }
        Some(due)
    }

    /// TIM1 AOE can enable a routed output at the next update.
    pub fn auto_enable_deadline(&self) -> Option<Tick> {
        if self.advanced
            && self.enabled
            && self.get(reg::CR1) & 1 != 0
            && self.active_arr != 0
            && self.get(reg::BDTR) & (1 << 14) != 0
            && !self.broken()
            && self.get(reg::BDTR) & (1 << 15) == 0
            && self.get(reg::CCER) & 0x1555 != 0
        {
            self.deadline_for_steps(self.steps_to_update()).ok()
        } else {
            None
        }
    }

    /// First counter clock that may set SR, irrespective of DIER (RM0383 §13.4.5).
    /// This is local to polling; an unmasked status flag must not wake the bus.
    pub fn flag_deadline(&self) -> Result<Option<Tick>, DeadlineOverflow> {
        if let Some(due) = self.filter_deadline() {
            return Ok(Some(
                self.counter_event(self.get(reg::DIER))
                    .map_or(due, |t| t.min(due))
                    .min(self.candidate_flag_deadline()?.unwrap_or(due)),
            ));
        }
        let possible = 1 | (u32::from(self.compare_mask) << 1);
        if self.get(reg::SR) & possible == possible {
            return Ok(None);
        }
        let mut future = self.clone();
        // Only UIF and CCxIF are raised by this model without a CPU write.
        // One preload transfer and at most 256 repetition periods suffice to
        // expose every flag that can still rise (RM0383 §§13.3.3, 13.4.5).
        for _ in 0..260 {
            let before = future.get(reg::SR);
            let Some(due) = future.candidate_flag_deadline()? else {
                return Ok(None);
            };
            future.sync(due);
            if future.get(reg::SR) != before {
                return Ok(Some(due));
            }
        }
        Ok(None)
    }

    fn candidate_flag_deadline(&self) -> Result<Option<Tick>, DeadlineOverflow> {
        if !self.counting() {
            return Ok(None);
        }
        let mut steps = self.steps_to_update();
        for i in 0..self.id.capabilities().channels as usize {
            if let Some(d) = self.steps_to_compare(i) {
                steps = steps.min(d);
            }
        }
        self.deadline_for_steps(steps).map(Some)
    }

    /// First prescaled counter transition (RM0383 §13.3.9).
    pub fn counter_deadline(&self) -> Result<Option<Tick>, DeadlineOverflow> {
        if !self.counting() {
            return Ok(None);
        }
        self.deadline_for_steps(1).map(Some)
    }

    fn deadline_for_steps(&self, steps: u64) -> Result<Tick, DeadlineOverflow> {
        debug_assert!(steps >= 1);
        debug_assert!(self.psc_phase < self.active_psc as u64 + 1);
        debug_assert!(self.divider > 0 && self.hclk_phase < self.divider);
        let clocks = steps
            .checked_mul(self.active_psc as u64 + 1)
            .and_then(|n| n.checked_sub(self.psc_phase))
            .ok_or(DeadlineOverflow)?;
        let ticks = clocks
            .checked_mul(self.divider)
            .and_then(|n| n.checked_sub(self.hclk_phase))
            .ok_or(DeadlineOverflow)?
            .div_ceil(self.multiplier);
        self.anchor
            .0
            .checked_add(ticks)
            .map(Tick)
            .ok_or(DeadlineOverflow)
    }
}

impl<I> mimop::state::RestoreState for Tim<I>
where
    I: TimInstance,
{
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        Ok(())
    }
    fn rebuild_caches(&mut self) {
        let caps = self.id.capabilities();
        self.advanced = caps.advanced;
        self.extra_channels = caps.cr2 & (15 << 20) != 0;
        self.rebuild_ocref_mask();
    }
}
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum TestTimId {
    Two,
    Nine,
}

#[cfg(test)]
impl TimInstance for TestTimId {
    fn capabilities(self) -> TimCapabilities {
        // Mirrors RM0383 TIM2 and TIM9 capabilities for SoC-independent engine tests.
        let general = TimCapabilities {
            counter_bits: 16,
            channels: 4,
            advanced: false,
            cr1: 0x3ff,
            cr2: 0xf8,
            smcr: 0xfff7,
            dier: 0x5f5f,
            sr: 0x1e5f,
            egr: 0x5f,
            ccmr1: 0xffff,
            ccmr2: 0xffff,
            ccer: 0xbbbb,
            psc: 0xffff,
            rcr: 0,
            bdtr: 0,
            dcr: 0x1f1f,
            dmar: 0xffff,
            or: 0,
        };
        match self {
            Self::Two => TimCapabilities {
                counter_bits: 32,
                or: 0xc00,
                ..general
            },
            Self::Nine => TimCapabilities {
                channels: 2,
                cr1: 0x38f,
                cr2: 0x70,
                smcr: 0xf7,
                dier: 0x47,
                sr: 0x647,
                egr: 0x47,
                ccmr1: 0x7f7f,
                ccmr2: 0,
                ccer: 0xbb,
                dcr: 0,
                dmar: 0,
                ..general
            },
        }
    }
}
#[cfg(test)]
mod deadline_tests {
    use super::*;

    #[test]
    fn deadline_overflow_is_distinct_from_no_event() {
        let mut tim = Tim::new(TestTimId::Two);
        tim.enabled = true;
        tim.regs[reg::CR1 as usize / 4] = 1;
        tim.active_arr = 100;
        tim.active_psc = 4;
        tim.anchor = Tick(u64::MAX - 1);
        assert_eq!(tim.counter_deadline(), Err(DeadlineOverflow));
        assert_eq!(tim.flag_deadline(), Err(DeadlineOverflow));
        tim.enabled = false;
        assert_eq!(tim.counter_deadline(), Ok(None));
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn stateful_reference_mask_tracks_ccmr_and_restore() {
        let mut tim = Tim::new(TestTimId::Two);
        assert_eq!(tim.stateful_ocref_mask, 0);
        tim.write(reg::CCMR1, 0x0000_3010, u32::MAX, Tick(0));
        assert_eq!(tim.stateful_ocref_mask, 0b11);
        // CC2 becomes an input, so its OC2M bits no longer own OC2REF.
        tim.write(reg::CCMR1, 0x0000_3110, u32::MAX, Tick(0));
        assert_eq!(tim.stateful_ocref_mask, 0b01);
        assert_eq!(tim.compare_mask, 0b1101);
        assert_eq!(tim.input_mask, 0b0010);
        tim.stateful_ocref_mask = 0;
        tim.compare_mask = 0;
        tim.input_mask = 0;
        mimop::state::RestoreState::rebuild_caches(&mut tim);
        assert_eq!(tim.stateful_ocref_mask, 0b01);
        assert_eq!(tim.compare_mask, 0b1101);
        assert_eq!(tim.input_mask, 0b0010);
        tim.reset(Tick(1));
        assert_eq!(tim.stateful_ocref_mask, 0);
        assert_eq!(tim.compare_mask, 0b1111);
        assert_eq!(tim.input_mask, 0);
        assert_eq!(Tim::new(TestTimId::Nine).compare_mask, 0b11);
    }
}
