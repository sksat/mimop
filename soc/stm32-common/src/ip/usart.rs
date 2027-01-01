//! ST USART v1, the SR/DR register model of F1/F4 (RM0383 §19). Serial events use absolute HCLK ticks.
//! RM0383 §19.3.2 idle preamble starts when CR1.UE and CR1.TE become enabled together,
//! regardless of write order. RCC gating lets an in-flight TX frame finish at its
//! latched end tick; queued TX and idle preambles wait for re-enable, while
//! paced RX frames occupy the wire even when reception is disabled at their start.
//! They are delivered only if CR1.UE, CR1.RE, and the RCC clock gate are enabled
//! both at frame start and at frame end.
//! A frame duration is floored to whole ticks after computing half-bit units.
//! BRR zero stalls starts; existing frames retain their latched end tick when
//! APB or USART configuration changes.
//! Clearing TE during a frame aborts it (RM0383 §19.3.2), including an idle
//! preamble; TC remains low after an abort until a later frame completes.
//! Clearing UE lets the current byte finish but starts no next byte until
//! re-enabled (RM0383 §19.6.4). TDR remains pending across either change.
pub use super::serial::WireEvent;
use super::serial::{Action, Timing};
use crate::ip::merge;
mod wire;

/// Register offsets (RM0383).
pub mod reg {
    /// SR offset (RM0383 §19.6).
    pub const SR: u32 = 0x00;
    /// DR offset (RM0383 §19.6).
    pub const DR: u32 = 0x04;
    /// BRR offset (RM0383 §19.6).
    pub const BRR: u32 = 0x08;
    /// CR1 offset (RM0383 §19.6).
    pub const CR1: u32 = 0x0c;
    /// CR2 offset (RM0383 §19.6).
    pub const CR2: u32 = 0x10;
    /// CR3 offset (RM0383 §19.6).
    pub const CR3: u32 = 0x14;
    /// GTPR offset (RM0383 §19.6).
    pub const GTPR: u32 = 0x18;
}

use mimop::time::Tick;
use std::collections::VecDeque;
/// USART control and status fields (RM0383 §19.6).
pub mod bit {
    pub use crate::ip::usart_v2::bit::{
        CR1_WAKE, CR2_CLKEN, CR2_CPHA, CR2_CPOL, CR2_LBCL, CR2_LBDIE, CR2_LINEN, CR3_CTSE,
        CR3_CTSIE, CR3_HDSEL, CR3_IREN, CR3_IRLP, CR3_NACK, CR3_ONEBIT, CR3_RTSE, CR3_SCEN,
    };
    pub const CR1_RWU: u32 = 2;
    pub const CR2_LBDL: u32 = 32;
    pub const CR1_PEIE: u32 = 1 << 8;
    pub const CR1_PCE: u32 = 1 << 10;
    pub const CR1_SBK: u32 = 1;
    pub const CR1_UE: u32 = 1 << 13;
    pub const CR1_M: u32 = 1 << 12;
    pub const CR1_OVER8: u32 = 1 << 15;
    pub const CR1_TE: u32 = 1 << 3;
    pub const CR1_RE: u32 = 1 << 2;
    pub const CR1_TXEIE: u32 = 1 << 7;
    pub const CR1_TCIE: u32 = 1 << 6;
    pub const CR1_RXNEIE: u32 = 1 << 5;
    pub const CR1_IDLEIE: u32 = 1 << 4;
    pub const SR_CTS: u32 = 1 << 9;
    pub const SR_LBD: u32 = 1 << 8;
    pub const SR_TXE: u32 = 1 << 7;
    pub const SR_TC: u32 = 1 << 6;
    pub const SR_RXNE: u32 = 1 << 5;
    pub const SR_IDLE: u32 = 1 << 4;
    pub const SR_ORE: u32 = 1 << 3;
    pub const SR_NF: u32 = 1 << 2;
    pub const SR_FE: u32 = 1 << 1;
    pub const SR_PE: u32 = 1;
    pub const CR3_DMAT: u32 = 1 << 7;
    pub const CR3_DMAR: u32 = 1 << 6;
    pub const CR3_EIE: u32 = 1;
}

// RM0383 §19.6: writable bits of each register.
const SR_WRITABLE: u32 = 0x360;
const DR_WRITABLE: u32 = 0x1ff;
const CR1_WRITABLE: u32 = 0xbfff;
const CR2_WRITABLE: u32 = 0x7f6f;
const CR3_WRITABLE: u32 = 0x0fff;

pub use crate::ip::serial::TxFrame;
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
struct Shift {
    data: Option<u16>,
    end: Tick,
}
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
struct Rx {
    data: u16,
    errors: u8,
    end: Tick,
    enabled_at_start: bool,
}
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
struct PendingRx {
    data: u16,
    errors: u8,
    at: Tick,
}

/// USART register and wire state.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Usart {
    sr: u32,
    dr: u16,
    brr: u32,
    cr1: u32,
    cr2: u32,
    cr3: u32,
    gtpr: u32,
    apb: u32,
    clock_enabled: bool,
    now: Tick,
    tdr: Option<u16>,
    shift: Option<Shift>,
    idle_pending: bool,
    tx: Vec<TxFrame>,
    rx: VecDeque<PendingRx>,
    rx_shift: Option<Rx>,
    idle_due: Option<Tick>,
    sr_read: bool,
    cts_high: bool,
    timing: Option<Box<Timing>>,
    host_period: Option<u32>,
}

impl Default for Usart {
    fn default() -> Self {
        Self::new()
    }
}

impl Usart {
    /// SoC integration: verify restored serial state before reconnecting the wire.
    pub fn valid_saved_state(&self) -> bool {
        const ERROR_MASK: u8 = (bit::SR_PE | bit::SR_FE | bit::SR_NF) as u8;
        self.apb != 0
            && self.timing.as_ref().is_none_or(|w| w.valid(self.now))
            && self
                .rx
                .iter()
                .all(|pending| pending.errors & !ERROR_MASK == 0)
            && self.rx_shift.is_none_or(|rx| rx.errors & !ERROR_MASK == 0)
    }
    /// Writable register bits (RM0383 §19.6).
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            reg::SR => SR_WRITABLE,
            reg::DR => DR_WRITABLE,
            reg::BRR | reg::GTPR => 0xffff,
            reg::CR1 => CR1_WRITABLE,
            reg::CR2 => CR2_WRITABLE,
            reg::CR3 => CR3_WRITABLE,
            _ => 0,
        }
    }

    /// Power-on state (RM0383 §19.6).
    pub fn new() -> Self {
        Self {
            sr: bit::SR_TXE | bit::SR_TC,
            dr: 0,
            brr: 0,
            cr1: 0,
            cr2: 0,
            cr3: 0,
            gtpr: 0,
            apb: 1,
            clock_enabled: true,
            now: Tick(0),
            tdr: None,
            shift: None,
            idle_pending: false,
            tx: Vec::new(),
            rx: VecDeque::new(),
            rx_shift: None,
            idle_due: None,
            sr_read: false,
            cts_high: false,
            timing: None,
            host_period: None,
        }
    }

    fn enabled_tx(&self) -> bool {
        self.cr1 & (bit::CR1_UE | bit::CR1_TE) == (bit::CR1_UE | bit::CR1_TE)
    }

    fn enabled_rx(&self) -> bool {
        self.clock_enabled && self.cr1 & (bit::CR1_UE | bit::CR1_RE) == (bit::CR1_UE | bit::CR1_RE)
    }

    fn data_mask(&self) -> u16 {
        if self.cr1 & (bit::CR1_M) != 0 {
            DR_WRITABLE as u16
        } else {
            0xff
        }
    }

    fn period(&self) -> u64 {
        let bit = if self.cr1 & (bit::CR1_OVER8) != 0 {
            ((self.brr >> 4) << 3) | (self.brr & 7)
        } else {
            self.brr & 0xffff
        };
        u64::from(bit) * u64::from(self.apb)
    }
    fn duration(&self) -> Option<u64> {
        let bit = self.period();
        if bit == 0 {
            return None;
        }
        let half = 2 * (1 + if self.cr1 & (bit::CR1_M) != 0 { 9 } else { 8 })
            + match (self.cr2 >> 12) & 3 {
                0 => 2,
                1 => 1,
                2 => 4,
                _ => 3,
            };
        Some(bit * half / 2)
    }

    fn start(&mut self, at: Tick) {
        if self.shift.is_some() || !self.clock_enabled || !self.enabled_tx() {
            return;
        }
        let Some(d) = self.duration() else { return };
        if self.idle_pending {
            self.idle_pending = false;
            self.sr &= !(bit::SR_TC);
            self.shift = Some(Shift {
                data: None,
                end: Tick(at.0 + d),
            });
            return;
        }
        if self.cts_high && self.cr3 & bit::CR3_CTSE != 0
            || self.timing.as_ref().is_some_and(|w| w.guard)
        {
            return;
        }
        if self.cr1 & bit::CR1_SBK != 0 {
            let low = self.period()
                * if self.cr2 & bit::CR2_LINEN != 0 {
                    13
                } else {
                    u64::from(self.data_mask().count_ones()) + 2
                };
            let w = self.wire();
            w.break_active = true;
            w.emit(WireEvent::Tx(at, false));
            w.schedule(Tick(at.0 + low), Action::BreakStop);
            w.emit(WireEvent::Break { at, low });
            self.sr &= !bit::SR_TC;
            self.shift = Some(Shift {
                data: None,
                end: Tick(at.0 + low + self.period()),
            });
            return;
        }
        if self.cr3 & bit::CR3_SCEN != 0 && self.cr2 >> 12 & 3 == 3 && self.tdr.is_some() {
            let half = self.period() / 2;
            if self.wire().defer_card(at, half) {
                return;
            }
        }
        if let Some(data) = self.tdr.take() {
            if self.timing.is_some() || self.cr2 & bit::CR2_CLKEN != 0 || self.single_wire() {
                self.drive(at, data);
            }
            self.sr |= bit::SR_TXE;
            if self.cr3 & bit::CR3_SCEN != 0 && self.cr2 >> 12 & 3 == 3 && self.enabled_rx() {
                let period = self.period();
                self.wire()
                    .sample_nack(Tick(at.0.saturating_add(d)), period);
            }
            self.shift = Some(Shift {
                data: Some(data & self.data_mask()),
                end: Tick(at.0 + d),
            });
        }
    }

    fn start_rx(&mut self, at: Tick) {
        if self.rx_shift.is_some() || self.rx.front().is_none_or(|r| r.at > at) {
            return;
        }
        let Some(d) = self.duration() else { return };
        let d = self.host_duration().unwrap_or(d);
        let mut pending = self.rx.pop_front().unwrap();
        if self.single_wire()
            && let Some(word) = self.shift.and_then(|s| s.data)
        {
            self.wire().bypass_pad();
            pending.data &= super::serial::overlap(
                word,
                self.shift.unwrap().end,
                Tick(at.0 + d),
                self.period(),
                self.data_mask().count_ones(),
            );
            pending.errors |= bit::SR_NF as u8;
            self.wire().emit(WireEvent::Collision(at));
        }
        self.rx_shift = Some(Rx {
            data: pending.data & self.data_mask(),
            errors: pending.errors,
            end: Tick(at.0 + d),
            enabled_at_start: self.enabled_rx(),
        });
    }

    /// Advance all due events in timestamp order; intermediate sync boundaries do not change results.
    pub fn sync(&mut self, now: Tick) {
        if now < self.now {
            return;
        }
        if self.timing.is_none()
            && self.rx.is_empty()
            && self.rx_shift.is_none()
            && self.idle_due.is_none()
            && self.shift.map_or(
                !self.idle_pending && self.tdr.is_none() && self.cr1 & bit::CR1_SBK == 0,
                |s| s.end > now,
            )
        {
            self.now = now;
            return;
        }
        self.start_rx(self.now);
        loop {
            let tx = self.shift.map(|s| s.end);
            let rx = self.rx_shift.map(|r| r.end);
            let rx_start =
                if !self.rx.is_empty() && self.rx_shift.is_none() && self.duration().is_some() {
                    self.rx.front().map(|r| Tick(r.at.0.max(self.now.0)))
                } else {
                    None
                };
            let due = [tx, rx, rx_start, self.idle_due, self.wire_due()]
                .into_iter()
                .flatten()
                .min();
            let Some(t) = due else { break };
            if t > now {
                break;
            }
            self.now = t;
            if self.wire_due() == Some(t) {
                self.service_wire(t);
            }
            if tx == Some(t) {
                let completed = self.shift.take().unwrap();
                if let Some(data) = completed.data {
                    self.tx.push(TxFrame { data, end: t });
                    if self.timing.is_some() {
                        self.release(t);
                    }
                } else if self
                    .timing
                    .as_mut()
                    .is_some_and(|w| std::mem::take(&mut w.break_active))
                {
                    self.cr1 &= !bit::CR1_SBK;
                    self.wire().emit(WireEvent::Release(t));
                }
                if self.tdr.is_none() && !self.timing.as_ref().is_some_and(|w| w.guard) {
                    self.sr |= bit::SR_TC;
                }
                self.start(t);
            }
            if rx == Some(t) {
                let received = self.rx_shift.take().unwrap();
                if received.enabled_at_start && self.enabled_rx() {
                    if received.errors & bit::SR_PE as u8 != 0
                        && self.cr3 & (bit::CR3_SCEN | bit::CR3_NACK)
                            == bit::CR3_SCEN | bit::CR3_NACK
                        && self.cr2 & (1 << 12) != 0
                    {
                        let end = Tick(t.0 + self.period());
                        self.wire().pulling_low = true;
                        self.wire().emit(WireEvent::Tx(t, false));
                        self.wire().schedule(end, Action::CardDrive(false));
                    }
                    self.deliver(received.data, received.errors);
                    self.idle_due = self.duration().map(|d| Tick(t.0 + d));
                }
            }
            self.start_rx(t);
            if self.idle_due == Some(t) {
                self.idle_due = None;
                if self.rx_shift.is_none() {
                    if self.cr1 & bit::CR1_RWU == 0 {
                        self.sr |= bit::SR_IDLE;
                    } else if self.cr1 & bit::CR1_WAKE == 0 {
                        self.cr1 &= !bit::CR1_RWU;
                    }
                }
            }
        }
        self.now = now;
        self.start(now);
        self.start_rx(now);
    }

    /// Pause frames in flight and drop starts missed while the receiver has no clock.
    pub fn skip_gated_interval(&mut self, now: Tick) {
        if now < self.now {
            return;
        }
        let dt = now.0 - self.now.0;
        if let Some(w) = &mut self.timing {
            w.delay(dt);
        }
        for end in [
            self.shift.as_mut().map(|s| &mut s.end),
            self.rx_shift.as_mut().map(|s| &mut s.end),
            self.idle_due.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            end.0 = end.0.saturating_add(dt);
        }
        while self.rx.front().is_some_and(|r| r.at <= now) {
            self.rx.pop_front();
        }
        self.now = now;
    }
    /// First due wire event.
    pub fn next_event(&self) -> Option<Tick> {
        [
            self.shift.map(|s| s.end),
            self.rx_shift.map(|r| r.end),
            if !self.rx.is_empty() && self.rx_shift.is_none() && self.duration().is_some() {
                self.rx.front().map(|r| Tick(r.at.0.max(self.now.0)))
            } else {
                None
            },
            self.idle_due,
            self.wire_due(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Read a register at `now`; SR/DR form the hardware flag-clear sequence.
    pub fn read(&mut self, offset: u32, now: Tick) -> u32 {
        self.sync(now);
        match offset {
            reg::SR => {
                self.sr_read = true;
                self.sr
            }
            reg::DR => {
                let data = self.dr as u32;
                self.sr &= !(bit::SR_RXNE);
                if self.sr_read {
                    // RM0383 §19.6.1: SR read followed by DR read clears PE, FE, NF, ORE, IDLE.
                    self.sr &= !(bit::SR_PE | bit::SR_FE | bit::SR_NF | bit::SR_ORE | bit::SR_IDLE);
                }
                self.sr_read = false;
                data
            }
            reg::BRR => self.brr,
            reg::CR1 => self.cr1,
            reg::CR2 => self.cr2,
            reg::CR3 => self.cr3,
            reg::GTPR => self.gtpr,
            _ => 0,
        }
    }

    /// Write selected byte lanes at `now` (RM0383 §19.6).
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32, now: Tick) {
        self.sync(now);
        match offset {
            reg::SR => {
                self.sr &=
                    !((!value) & lanes & (bit::SR_CTS | bit::SR_LBD | bit::SR_TC | bit::SR_RXNE))
            }
            reg::DR => {
                if lanes & DR_WRITABLE == 0 {
                    return;
                }
                let data = (value & lanes & DR_WRITABLE) as u16;
                self.tdr = Some(data);
                self.sr &= !(bit::SR_TXE);
                if self.sr_read {
                    self.sr &= !(bit::SR_TC);
                }
                self.sr_read = false;
                self.start(now)
            }
            reg::BRR => {
                self.brr = merge(self.brr, value, lanes, 0xffff);
                self.start(now);
                self.start_rx(now)
            }
            reg::CR1 => {
                let old = self.cr1;
                self.cr1 = merge(self.cr1, value, lanes, CR1_WRITABLE);
                if self.cr1 & bit::CR1_RWU != 0
                    && self.cr1 & bit::CR1_WAKE == 0
                    && self.enabled_rx()
                {
                    self.idle_due = self.duration().map(|d| Tick(now.0 + d));
                }
                // RM0383 §19.3.2: TE clear loses the current frame; TC stays low
                // until a later frame completes. An idle line keeps its TC.
                if old & bit::CR1_TE != 0 && self.cr1 & bit::CR1_TE == 0 {
                    if self.shift.take().is_some() {
                        if let Some(w) = &mut self.timing {
                            w.pending
                                .retain(|(_, a)| !matches!(a, Action::Tx(_) | Action::Edge(..)));
                            w.pending.retain(|v| !matches!(v.1, Action::BreakStop));
                            w.break_active = false;
                            w.received = None;
                            w.tx = None;
                            w.emit(WireEvent::Release(now));
                        }
                        self.sr &= !bit::SR_TC;
                    }
                    self.idle_pending = false;
                }
                if old & (bit::CR1_UE | bit::CR1_TE) != (bit::CR1_UE | bit::CR1_TE)
                    && self.enabled_tx()
                {
                    self.idle_pending = self.cr3 & bit::CR3_SCEN == 0;
                }
                self.start(now);
                self.start_rx(now)
            }
            reg::CR2 => {
                self.cr2 = merge(self.cr2, value, lanes, CR2_WRITABLE);
                self.start_rx(now);
            }
            reg::CR3 => {
                self.cr3 = merge(self.cr3, value, lanes, CR3_WRITABLE);
                self.start(now);
            }
            reg::GTPR => self.gtpr = merge(self.gtpr, value, lanes, 0xffff),
            _ => {}
        }
        if (self.timing.is_some() || self.cr3 & bit::CR3_SCEN != 0)
            && matches!(offset, reg::CR1 | reg::CR2 | reg::CR3 | reg::GTPR)
        {
            self.update_card_clock();
        }
    }

    /// Update HCLK cycles per PCLK after synchronizing existing frames.
    pub fn set_apb_divider(&mut self, div: u32, now: Tick) {
        self.sync(now);
        if self.apb == div {
            return;
        }
        self.apb = div.max(1);
        self.start(now);
        self.start_rx(now)
    }

    /// Apply the RCC gate after servicing events through `now`.
    pub fn set_clock_enabled(&mut self, enabled: bool, now: Tick) {
        self.sync(now);
        self.clock_enabled = enabled;
        self.update_card_clock();
        if enabled {
            self.start(now);
            self.start_rx(now);
        }
    }

    pub fn has_tx(&self) -> bool {
        !self.tx.is_empty()
    }
    /// Drain completed transmitted data frames.
    pub fn take_tx(&mut self) -> Vec<TxFrame> {
        std::mem::take(&mut self.tx)
    }

    /// Whether UE and TE are both enabled.
    pub fn tx_enabled(&self) -> bool {
        self.clock_enabled && self.enabled_tx()
    }

    /// Restore peripheral state while retaining external wire input and completed output.
    pub fn reset(&mut self) {
        let tx = std::mem::take(&mut self.tx);
        let rx = std::mem::take(&mut self.rx);
        let host_period = self.host_period;
        let now = self.now;
        let apb = self.apb;
        let clock_enabled = self.clock_enabled;
        let cts = self.cts_high;
        *self = Self::new();
        self.tx = tx;
        self.rx = rx;
        self.host_period = host_period;
        self.now = now;
        self.apb = apb;
        self.clock_enabled = clock_enabled;
        self.cts_high = cts;
    }

    /// SoC integration: transfer queued wire input from the previous instance during peripheral reset.
    pub fn inherit_wire_input(&mut self, previous: &mut Self) {
        self.rx = std::mem::take(&mut previous.rx);
    }

    /// SoC integration: read snapshot registers without consuming receive data or clearing status.
    pub fn snapshot_registers(&self) -> (u32, u32, u32, u32, u32, bool) {
        (
            self.sr,
            self.cr1,
            self.cr2,
            self.cr3,
            self.brr,
            self.shift.is_some(),
        )
    }

    /// Side-effect-free register view for board VCP timing and capability checks.
    pub fn config(&self, offset: u32) -> Option<u32> {
        Some(match offset {
            reg::SR => self.sr,
            reg::BRR => self.brr,
            reg::CR1 => self.cr1,
            reg::CR2 => self.cr2,
            reg::CR3 => self.cr3,
            reg::GTPR => self.gtpr,
            _ => return None,
        })
    }

    pub fn set_rx_baud(&mut self, hz: u32, baud: Option<u32>) {
        self.host_period = baud.filter(|v| *v != 0).map(|b| (hz / b).max(1));
    }
    fn host_duration(&self) -> Option<u64> {
        let period = u64::from(self.host_period?);
        let half =
            2 * (1 + self.data_mask().count_ones()) + [2, 1, 4, 3][(self.cr2 >> 12 & 3) as usize];
        Some(period * u64::from(half) / 2)
    }
    pub fn rx_frame_ticks(&self) -> Option<u64> {
        self.duration().map(|d| self.host_duration().unwrap_or(d))
    }
    pub fn frame_ticks(&self) -> Option<u64> {
        self.duration()
    }

    /// Whether the programmed receiver and its APB clock are active.
    pub fn rx_enabled(&self) -> bool {
        self.enabled_rx()
    }

    /// Deliver a byte immediately; this host path does not raise IDLE.
    pub fn inject_rx(&mut self, data: u16, now: Tick) {
        self.sync(now);
        if !self.clock_enabled
            || self.cr1 & (bit::CR1_UE | bit::CR1_RE) != (bit::CR1_UE | bit::CR1_RE)
        {
            return;
        }
        self.deliver(data & self.data_mask(), 0);
    }

    /// Queue a paced wire frame; at most 512 outstanding frames are held.
    /// A late request cannot rewind virtual time, so it starts no earlier than `now`.
    pub fn push_rx(&mut self, data: u16, at: Tick) -> bool {
        self.push_rx_with_errors(data, 0, at)
    }

    pub fn push_rx_error(
        &mut self,
        data: u16,
        error: mimop::fault::UartLineError,
        at: Tick,
    ) -> bool {
        use mimop::fault::UartLineError;
        let (data, errors) = match error {
            UartLineError::Framing => (data, bit::SR_FE),
            // RM0383 §19.6.4 CR1.PCE: check parity only when enabled.
            // Freeze the error with the queued frame even if CR1 later changes.
            UartLineError::Parity => (
                data,
                if self.cr1 & bit::CR1_PCE != 0 {
                    bit::SR_PE
                } else {
                    0
                },
            ),
            UartLineError::Break => (0, bit::SR_FE),
            UartLineError::Noise => (data, bit::SR_NF),
        };
        self.push_rx_with_errors(data, errors as u8, at)
    }

    fn push_rx_with_errors(&mut self, data: u16, errors: u8, at: Tick) -> bool {
        if self.rx.len() + usize::from(self.rx_shift.is_some()) >= 512 {
            return false;
        }
        let position = self
            .rx
            .iter()
            .position(|queued| queued.at > at)
            .unwrap_or(self.rx.len());
        self.rx.insert(
            position,
            PendingRx {
                data: data & DR_WRITABLE as u16,
                errors,
                at,
            },
        );
        self.start_rx(self.now);
        true
    }

    /// Combined interrupt output.
    pub fn irq_line(&self) -> bool {
        (self.cr3 & bit::CR3_CTSIE != 0 && self.sr & bit::SR_CTS != 0)
            || (self.cr2 & bit::CR2_LBDIE != 0 && self.sr & bit::SR_LBD != 0)
            || (self.cr1 & bit::CR1_TXEIE != 0 && self.sr & bit::SR_TXE != 0)
            || (self.cr1 & bit::CR1_TCIE != 0 && self.sr & bit::SR_TC != 0)
            || (self.cr1 & bit::CR1_RXNEIE != 0 && self.sr & (bit::SR_RXNE | bit::SR_ORE) != 0)
            || (self.cr1 & bit::CR1_IDLEIE != 0 && self.sr & bit::SR_IDLE != 0)
            || (self.cr1 & bit::CR1_PEIE != 0 && self.sr & bit::SR_PE != 0)
            || (self.cr3 & (bit::CR3_EIE | bit::CR3_DMAR) == (bit::CR3_EIE | bit::CR3_DMAR)
                && self.sr & (bit::SR_ORE | bit::SR_FE | bit::SR_NF) != 0)
    }

    /// TX DMA request.
    pub fn tx_dma_request(&self) -> bool {
        self.cr3 & bit::CR3_DMAT != 0 && self.sr & bit::SR_TXE != 0
    }

    /// RX DMA request.
    pub fn rx_dma_request(&self) -> bool {
        self.cr3 & bit::CR3_DMAR != 0 && self.sr & bit::SR_RXNE != 0
    }
}

impl mimop::state::RestoreState for Usart {
    fn validate_restored(&self) -> Result<(), mimop::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop::state::StateError::InvalidState("Usart state".into()))
        }
    }
    fn rebuild_caches(&mut self) {}
}

#[cfg(test)]
mod line_error_tests {
    use super::*;
    use mimop::fault::UartLineError;

    #[test]
    fn error_flags_clear_after_sr_then_dr_and_irq_gates_follow_rm0383() {
        let mut uart = Usart::new();
        uart.write(reg::BRR, 16, u32::MAX, Tick(0));
        uart.write(
            reg::CR1,
            bit::CR1_UE | bit::CR1_RE | bit::CR1_PEIE | bit::CR1_PCE,
            u32::MAX,
            Tick(0),
        );
        assert!(uart.push_rx_error(0x51, UartLineError::Parity, Tick(0)));
        let due = uart.next_event().unwrap();
        uart.sync(due);
        assert_ne!(uart.read(reg::SR, due) & bit::SR_PE, 0);
        assert!(uart.irq_line());
        assert_eq!(uart.read(reg::DR, due), 0x51);
        assert_eq!(uart.read(reg::SR, due) & bit::SR_PE, 0);
        for (error, flag, data) in [
            (UartLineError::Framing, bit::SR_FE, 0x51),
            (UartLineError::Noise, bit::SR_NF, 0x51),
            (UartLineError::Break, bit::SR_FE, 0),
        ] {
            let mut uart = Usart::new();
            uart.write(reg::BRR, 16, u32::MAX, Tick(0));
            uart.write(reg::CR1, bit::CR1_UE | bit::CR1_RE, u32::MAX, Tick(0));
            uart.write(reg::CR3, bit::CR3_EIE, u32::MAX, Tick(0));
            assert!(uart.push_rx_error(0x51, error, Tick(0)));
            let due = uart.next_event().unwrap();
            uart.sync(due);
            assert_eq!(uart.read(reg::SR, due) & flag, flag);
            assert!(!uart.irq_line());
            uart.write(reg::CR3, bit::CR3_EIE | bit::CR3_DMAR, u32::MAX, due);
            assert!(uart.irq_line());
            assert_eq!(uart.read(reg::DR, due), data);
            assert_eq!(uart.read(reg::SR, due) & flag, 0);
        }
    }

    #[test]
    fn parity_disabled_at_enqueue_delivers_data_without_error() {
        let mut uart = Usart::new();
        uart.write(reg::BRR, 16, u32::MAX, Tick(0));
        uart.write(reg::CR1, bit::CR1_UE | bit::CR1_RE, u32::MAX, Tick(0));
        assert!(uart.push_rx_error(0x51, UartLineError::Parity, Tick(0)));
        uart.write(
            reg::CR1,
            bit::CR1_UE | bit::CR1_RE | bit::CR1_PCE,
            u32::MAX,
            Tick(0),
        );
        let due = uart.next_event().unwrap();
        uart.sync(due);
        assert_eq!(uart.read(reg::SR, due) & bit::SR_PE, 0);
        assert_eq!(uart.read(reg::DR, due), 0x51);
    }
}

#[cfg(test)]
mod mode_contract {
    use super::{bit::*, reg::*, *};
    fn port(a: u32, b: u32, c: u32) -> Usart {
        let mut u = Usart::new();
        u.observe_wire();
        for (r, v) in [(BRR, 16), (CR2, b), (CR3, c), (CR1, CR1_UE | CR1_RE | a)] {
            u.write(r, v, !0, Tick(0));
        }
        u
    }
    // RM0383 §19.3 hardware flow control and §19.6.1 SR.
    #[test]
    fn cts_holds_pending_word_and_rts_tracks_unread_data() {
        let mut u = port(CR1_TE, 0, CR3_RTSE | CR3_CTSE | CR3_CTSIE);
        u.sample_cts(true, Tick(1));
        assert!(u.irq_line());
        u.write(SR, !SR_CTS, !0, Tick(2));
        assert!(!u.irq_line());
        u.write(DR, 65, !0, Tick(3));
        u.sync(Tick(500));
        assert!(u.take_tx().is_empty());
        u.sample_cts(false, Tick(501));
        u.inject_rx(7, Tick(502));
        assert_eq!(u.rts_high(), Some(true));
        assert_eq!(u.read(DR, Tick(661)), 7);
        assert_eq!(u.rts_high(), Some(false));
        assert_eq!(u.take_tx()[0].end, Tick(661));
    }
    // RM0008 §27.3 LIN, multiprocessor communication, synchronous transmission.
    #[test]
    fn break_threshold_and_address_wake() {
        let mut u = port(0, CR2_LINEN | CR2_LBDIE | 32, 0);
        u.push_break(Tick(5), 176);
        u.sync(Tick(180));
        assert!(!u.irq_line());
        u.sync(Tick(181));
        assert!(u.irq_line());
        let mut u = port(CR1_M | CR1_WAKE | CR1_RWU, 3, 0);
        u.inject_rx(0x102, Tick(1));
        assert_eq!(u.read(SR, Tick(1)) & SR_RXNE, 0);
        u.inject_rx(0x103, Tick(2));
        assert_eq!(u.read(DR, Tick(2)), 0x103);
    }
    // RM0383 §19.3 synchronous mode. Host observation is rebound on restore.
    #[test]
    fn clock_resume() {
        let mut u = port(CR1_TE, CR2_CLKEN | CR2_LBCL, 0);
        u.write(DR, 0xa5, !0, Tick(1));
        u.sync(Tick(215));
        let mut v: Usart = postcard::from_bytes(&postcard::to_allocvec(&u).unwrap()).unwrap();
        v.observe_wire();
        let first = u.take_wire_events();
        for t in 216..=330 {
            u.sync(Tick(t));
        }
        v.sync(Tick(330));
        let rest = v.take_wire_events();
        assert_eq!(rest, u.take_wire_events());
        assert_eq!(
            first
                .iter()
                .chain(&rest)
                .filter(|e| matches!(e, WireEvent::Ck(..)))
                .count(),
            16
        );
    }
}

#[cfg(test)]
mod wire_contract {
    use super::{bit::*, reg::*, *};
    // RM0383 §19.3 smartcard mode and §19.6.6 CR3.NACK.
    #[test]
    fn parity_rejection_drives_nack_for_one_bit() {
        let mut u = Usart::new();
        u.observe_wire();
        for (r, v) in [
            (BRR, 16),
            (CR3, CR3_SCEN | CR3_NACK),
            (CR2, 1 << 12),
            (CR1, CR1_PCE | CR1_M | CR1_RE | CR1_UE),
        ] {
            u.write(r, v, !0, Tick(0));
        }
        u.push_rx_error(0, mimop::fault::UartLineError::Parity, Tick(0));
        u.sync(Tick(168));
        assert_eq!(u.tx_pad_at(Tick(168)), Some(false));
        u.sync(Tick(184));
        let events = u.take_wire_events();
        assert!(events.contains(&WireEvent::Tx(Tick(168), false)));
        assert!(events.contains(&WireEvent::Tx(Tick(184), true)));
    }
    // RM0383 §19.3 LIN mode and §19.6.4 SBK.
    #[test]
    fn lin_break_includes_high_delimiter() {
        let mut u = Usart::new();
        u.observe_wire();
        for (r, v) in [
            (BRR, 16),
            (CR2, CR2_LINEN),
            (CR1, CR1_TE | CR1_UE | CR1_SBK),
        ] {
            u.write(r, v, !0, Tick(0));
        }
        assert_eq!(u.read(CR1, Tick(368)) & CR1_SBK, 0);
        assert_eq!(u.read(SR, Tick(383)) & SR_TC, 0);
        assert_ne!(u.read(SR, Tick(384)) & SR_TC, 0);
    }
}
