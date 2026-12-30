//! STM32G0, STM32L4 and STM32H7 USART v2 and LPUART register and wire engine (RM0444 USART/LPUART chapters).
//! By default one tick is one HCLK cycle and PCLK uses the SoC APB divider. Selecting
//! another kernel source belongs to the SoC, as an HCLK:kernel ratio or through the
//! instance conversion. Frame duration is latched at start and floored to whole ticks
//! unless the instance conversion rounds. TE enable schedules one idle frame. TE clear
//! aborts the current frame, whereas UE clear lets it finish (RM0444 transmitter
//! enable/disable and USART enable sequences). The RCC gate likewise lets an active
//! frame finish, but prevents the next start. Incoming frames occupy the wire even
//! when RE is disabled; delivery requires UE, RE and the gate at start and finish.
use crate::ip::merge;
pub use crate::ip::serial::TxFrame;
use mimop_core::time::Tick;
use std::collections::VecDeque;

/// RM0444 USART/LPUART register offsets.
pub mod reg {
    pub const CR1: u32 = 0;
    pub const CR2: u32 = 4;
    pub const CR3: u32 = 8;
    pub const BRR: u32 = 12;
    pub const GTPR: u32 = 16;
    pub const RTOR: u32 = 20;
    pub const RQR: u32 = 24;
    pub const ISR: u32 = 28;
    pub const ICR: u32 = 32;
    pub const RDR: u32 = 36;
    pub const TDR: u32 = 40;
    pub const PRESC: u32 = 44;
}
/// RM0444 USART/LPUART control and status bits.
pub mod bit {
    pub const CR1_UE: u32 = 1;
    pub const CR1_UESM: u32 = 1 << 1;
    pub const CR1_RE: u32 = 1 << 2;
    pub const CR1_TE: u32 = 1 << 3;
    pub const CR1_IDLEIE: u32 = 1 << 4;
    pub const CR1_RXNEIE: u32 = 1 << 5;
    pub const CR1_TCIE: u32 = 1 << 6;
    pub const CR1_TXEIE: u32 = 1 << 7;
    pub const CR1_PEIE: u32 = 1 << 8;
    pub const CR1_PCE: u32 = 1 << 10;
    pub const CR1_M0: u32 = 1 << 12;
    pub const CR1_CMIE: u32 = 1 << 14;
    pub const CR1_OVER8: u32 = 1 << 15;
    pub const CR1_M1: u32 = 1 << 28;
    pub const CR1_FIFOEN: u32 = 1 << 29;
    pub const CR1_TXFEIE: u32 = 1 << 30;
    pub const CR1_RXFFIE: u32 = 1 << 31;
    pub const CR2_CLKEN: u32 = 1 << 11;
    pub const CR2_STOP: u32 = 3 << 12;
    pub const CR2_LINEN: u32 = 1 << 14;
    pub const CR2_ABREN: u32 = 1 << 20;
    pub const CR2_RTOEN: u32 = 1 << 23;
    pub const CR3_EIE: u32 = 1;
    pub const CR3_IREN: u32 = 1 << 1;
    pub const CR3_HDSEL: u32 = 1 << 3;
    pub const CR3_SCEN: u32 = 1 << 5;
    pub const CR3_DMAR: u32 = 1 << 6;
    pub const CR3_DMAT: u32 = 1 << 7;
    pub const CR3_RTSE: u32 = 1 << 8;
    pub const CR3_CTSE: u32 = 1 << 9;
    pub const CR3_CTSIE: u32 = 1 << 10;
    pub const CR3_OVRDIS: u32 = 1 << 12;
    pub const CR3_DEM: u32 = 1 << 14;
    pub const CR3_WUS: u32 = 3 << 20;
    pub const WUS_START: u32 = 2 << 20;
    pub const WUS_RXNE: u32 = 3 << 20;
    pub const CR3_WUFIE: u32 = 1 << 22;
    pub const ISR_WUF: u32 = 1 << 20;
    pub const ICR_WUCF: u32 = 1 << 20;
    pub const CR3_TXFTIE: u32 = 1 << 23;
    pub const CR3_RXFTIE: u32 = 1 << 28;
    pub const ISR_PE: u32 = 1;
    pub const ISR_FE: u32 = 1 << 1;
    pub const ISR_NE: u32 = 1 << 2;
    pub const ISR_ORE: u32 = 1 << 3;
    pub const ISR_IDLE: u32 = 1 << 4;
    pub const ISR_RXFNE: u32 = 1 << 5;
    pub const ISR_RXNE: u32 = ISR_RXFNE;
    pub const ISR_TC: u32 = 1 << 6;
    pub const ISR_TXFNF: u32 = 1 << 7;
    pub const ISR_TXE: u32 = ISR_TXFNF;
    pub const ISR_CTSIF: u32 = 1 << 9;
    pub const ISR_CTS: u32 = 1 << 10;
    pub const ISR_BUSY: u32 = 1 << 16;
    pub const ISR_TEACK: u32 = 1 << 21;
    pub const ISR_REACK: u32 = 1 << 22;
    pub const ISR_TXFE: u32 = 1 << 23;
    pub const ISR_RXFF: u32 = 1 << 24;
    pub const ISR_RXFT: u32 = 1 << 26;
    pub const ISR_TXFT: u32 = 1 << 27;
    pub const ICR_PECF: u32 = 1;
    pub const ICR_FECF: u32 = 1 << 1;
    pub const ICR_NCF: u32 = 1 << 2;
    pub const ICR_ORECF: u32 = 1 << 3;
    pub const ICR_IDLECF: u32 = 1 << 4;
    pub const ICR_TCCF: u32 = 1 << 6;
    pub const ICR_CTSCF: u32 = 1 << 9;
    pub const RQR_RXFRQ: u32 = 1 << 3;
    pub const RQR_TXFRQ: u32 = 1 << 4;
}
/// Register masks and implementation class from RM0444's USART implementation table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsartV2Capabilities {
    pub flow_control: bool,
    pub fifo: bool,
    pub lp: bool,
    pub cr1: u32,
    pub cr2: u32,
    pub cr3: u32,
    pub brr: u32,
    pub gtpr: u32,
    pub rtor: u32,
    pub rqr: u32,
    pub icr: u32,
    pub presc: u32,
}
impl UsartV2Capabilities {
    pub const FULL: Self = Self {
        flow_control: false,
        fifo: true,
        lp: false,
        cr1: 0xffff_ffff,
        cr2: 0xffff_ff79,
        cr3: 0xfffe_ffff,
        brr: 0xffff,
        gtpr: 0xffff,
        rtor: 0xffff_ffff,
        rqr: 0x1f,
        icr: 0x123bff,
        presc: 0xf,
    };
    // USART3/4 have the reduced RM0444 implementation despite SVD derivedFrom USART1.
    pub const BASIC: Self = Self {
        flow_control: false,
        fifo: false,
        lp: false,
        cr1: 0x1000_ffff,
        cr2: 0xff0f_ff79,
        cr3: 0x0000_f7ff,
        brr: 0xffff,
        gtpr: 0xffff,
        rtor: 0,
        rqr: 0x1f,
        icr: 0x3ff,
        presc: 0,
    };
    pub const LP: Self = Self {
        flow_control: false,
        fifo: true,
        lp: true,
        cr1: 0xf3ff_7fff,
        cr2: 0xff0f_b010,
        cr3: 0xfef0_f7c9,
        brr: 0xfffff,
        gtpr: 0,
        rtor: 0,
        rqr: 0x1f,
        icr: 0x12025f,
        presc: 0xf,
    };
    fn mask(self, offset: u32) -> u32 {
        match offset {
            reg::CR1 => self.cr1,
            reg::CR2 => self.cr2,
            reg::CR3 => self.cr3,
            reg::BRR => self.brr,
            reg::GTPR => self.gtpr,
            reg::RTOR => self.rtor,
            reg::RQR => self.rqr,
            reg::ICR => self.icr,
            reg::TDR => 0x1ff,
            reg::PRESC => self.presc,
            _ => 0,
        }
    }
}
/// SoC supplied USART instance and capabilities.
pub trait UsartV2Instance:
    Copy + Eq + core::fmt::Debug + serde::Serialize + serde::de::DeserializeOwned
{
    fn capabilities(self) -> UsartV2Capabilities;
    /// The SoC must supply the Stop kernel gate and EXTI routing.
    fn stop_wakeup(self) -> bool {
        false
    }

    /// Preserve BRR fractions until the SoC clock conversion. Only scheduled
    /// frames advance phase, queries operate on a copy of the instance.
    fn frame_delay(&mut self, numerator: u64, denominator: u64, _rx: bool) -> u64 {
        self.cpu_ticks(numerator / denominator)
    }
    fn end_burst(&mut self, _rx: bool) {}
    /// Independent kernel clocks may have a fractional ratio to the CPU.
    /// The default APB divider already yields CPU ticks.
    #[inline(always)]
    fn cpu_ticks(self, ticks: u64) -> u64 {
        ticks
    }
}

/// Opt-in clock state stays in the SoC-owned instance, preserving APB-only snapshots.
pub trait KernelClock: UsartV2Instance {
    fn set_ratio(&mut self, cpu_cycles: u64, kernel_cycles: u64);
}
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
struct Shift {
    data: Option<u16>,
    end: Tick,
}
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
struct PendingRx {
    data: u16,
    errors: u8,
    at: Tick,
}
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
struct RxShift {
    data: u16,
    errors: u8,
    end: Tick,
    enabled_at_start: bool,
}
/// USART register and wire state; instance identity remains SoC owned.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct UsartV2<I> {
    id: I,
    regs: [u32; 12],
    apb: u32,
    // Derived from the SoC power state on restore.
    #[serde(skip)]
    stopped: bool,
    // Derived from the pads on restore.
    #[serde(skip)]
    cts_high: bool,
    // Derived from RCC on restore. G0's serialized integer divider stays unchanged.
    #[serde(skip)]
    kernel_ratio: Option<(u32, u32)>,
    clock_enabled: bool,
    now: Tick,
    tx_fifo: VecDeque<u16>,
    rx_fifo: VecDeque<u16>,
    shift: Option<Shift>,
    idle_pending: bool,
    tx: Vec<TxFrame>,
    rx: VecDeque<PendingRx>,
    rx_shift: Option<RxShift>,
    idle_due: Option<Tick>,
    #[serde(skip)]
    unsupported: Option<&'static str>,
}
impl<I: UsartV2Instance> UsartV2<I> {
    pub fn new(id: I) -> Self {
        Self {
            id,
            regs: [0, 0, 0, 0, 0, 0, 0, bit::ISR_TXE | bit::ISR_TC, 0, 0, 0, 0],
            apb: 1,
            stopped: false,
            cts_high: false,
            kernel_ratio: None,
            clock_enabled: true,
            now: Tick(0),
            tx_fifo: VecDeque::new(),
            rx_fifo: VecDeque::new(),
            shift: None,
            idle_pending: false,
            tx: Vec::new(),
            rx: VecDeque::new(),
            rx_shift: None,
            idle_due: None,
            unsupported: None,
        }
    }
    pub fn id(&self) -> I {
        self.id
    }
    fn cap(&self) -> UsartV2Capabilities {
        self.id.capabilities()
    }
    pub fn writable_mask(&self, offset: u32) -> u32 {
        self.cap().mask(offset)
    }
    fn r(&self, offset: u32) -> u32 {
        self.regs[(offset / 4) as usize]
    }
    fn fifo(&self) -> bool {
        self.cap().fifo && self.r(reg::CR1) & bit::CR1_FIFOEN != 0
    }
    fn depth(&self) -> usize {
        if self.fifo() { 8 } else { 1 }
    }
    fn enabled_tx(&self) -> bool {
        self.r(reg::CR1) & (bit::CR1_UE | bit::CR1_TE) == bit::CR1_UE | bit::CR1_TE
    }
    fn enabled_rx(&self) -> bool {
        self.clock_enabled
            && self.r(reg::CR1) & (bit::CR1_UE | bit::CR1_RE) == bit::CR1_UE | bit::CR1_RE
    }
    fn data_mask(&self) -> u16 {
        let cr1 = self.r(reg::CR1);
        let word_bits = match cr1 & (bit::CR1_M1 | bit::CR1_M0) {
            bit::CR1_M1 => 7,
            bit::CR1_M0 => 9,
            _ => 8,
        };
        // RM0444 USART character description: parity takes the word MSB.
        (1 << (word_bits - u32::from(cr1 & bit::CR1_PCE != 0))) - 1
    }
    fn rx_word_mask(&self) -> u16 {
        let cr1 = self.r(reg::CR1);
        let word_bits = match cr1 & (bit::CR1_M1 | bit::CR1_M0) {
            bit::CR1_M1 => 7,
            bit::CR1_M0 => 9,
            _ => 8,
        };
        (1 << word_bits) - 1
    }
    fn prescaler(&self) -> u64 {
        const DIV: [u64; 16] = [1, 2, 4, 6, 8, 10, 12, 16, 32, 64, 128, 256, 1, 1, 1, 1];
        DIV[(self.r(reg::PRESC) & 15) as usize]
    }
    fn frame_ratio(&self) -> Option<(u64, u64)> {
        let brr = self.r(reg::BRR);
        let cr1 = self.r(reg::CR1);
        let stop = (self.r(reg::CR2) >> 12) & 3;
        if stop == 1 || stop == 3 {
            return None;
        }
        let bits: u32 =
            1 + match cr1 & (bit::CR1_M1 | bit::CR1_M0) {
                bit::CR1_M1 => 7,
                bit::CR1_M0 => 9,
                _ => 8,
            } + if stop == 2 { 2 } else { 1 };
        let (hclk, kernel) = self.kernel_ratio.unwrap_or((self.apb, 1));
        if kernel == 0 {
            return None;
        }
        let div = self.prescaler() * u64::from(hclk);
        let ticks = if self.cap().lp {
            if brr < 0x300 {
                return None;
            }
            u64::from(brr) * div * u64::from(bits)
        } else {
            let unit = if cr1 & bit::CR1_OVER8 != 0 {
                ((brr >> 4) << 3) | (brr & 7)
            } else {
                brr
            };
            if unit == 0 {
                return None;
            }
            u64::from(unit) * div * u64::from(bits)
        };
        let scale = if self.cap().lp { 256 } else { 1 };
        Some((ticks, scale * u64::from(kernel)))
    }
    fn duration(&self) -> Option<u64> {
        let (n, d) = self.frame_ratio()?;
        let mut id = self.id;
        id.end_burst(false);
        Some(id.frame_delay(n, d, false).max(1))
    }
    fn next_delay(&mut self, rx: bool) -> Option<u64> {
        let (n, d) = self.frame_ratio()?;
        Some(self.id.frame_delay(n, d, rx).max(1))
    }
    pub fn frame_ticks(&self) -> Option<u64> {
        self.duration()
    }
    fn refresh(&mut self) {
        let mut s = self.r(reg::ISR)
            & !(bit::ISR_RXFNE
                | bit::ISR_TXFNF
                | bit::ISR_TXFE
                | bit::ISR_RXFF
                | bit::ISR_RXFT
                | bit::ISR_TXFT
                | bit::ISR_BUSY
                | bit::ISR_TEACK
                | bit::ISR_REACK);
        if !self.rx_fifo.is_empty() {
            s |= bit::ISR_RXFNE
        }
        if self.tx_fifo.len() < self.depth() {
            s |= bit::ISR_TXFNF
        }
        if self.fifo() {
            if self.tx_fifo.is_empty() {
                s |= bit::ISR_TXFE
            }
            if self.rx_fifo.len() == 8 {
                s |= bit::ISR_RXFF
            }
            const THRESH: [usize; 8] = [1, 2, 4, 6, 7, 8, 8, 8];
            if self.tx_fifo.len() <= 8 - THRESH[((self.r(reg::CR3) >> 29) & 7) as usize] {
                s |= bit::ISR_TXFT
            }
            if self.rx_fifo.len() >= THRESH[((self.r(reg::CR3) >> 25) & 7) as usize] {
                s |= bit::ISR_RXFT
            }
        }
        if self.rx_shift.is_some() {
            s |= bit::ISR_BUSY
        }
        if self.clock_enabled && self.r(reg::CR1) & bit::CR1_UE != 0 {
            if self.r(reg::CR1) & bit::CR1_TE != 0 {
                s |= bit::ISR_TEACK
            }
            if self.r(reg::CR1) & bit::CR1_RE != 0 {
                s |= bit::ISR_REACK
            }
        }
        self.regs[(reg::ISR / 4) as usize] = s;
    }
    fn start(&mut self, at: Tick) {
        if self.shift.is_some() || !self.clock_enabled || !self.enabled_tx() {
            return;
        }
        if !self.idle_pending
            && (self.tx_fifo.is_empty() || (self.cts_high && self.r(reg::CR3) & bit::CR3_CTSE != 0))
        {
            self.id.end_burst(false);
            return;
        }
        let Some(d) = self.next_delay(false) else {
            return;
        };
        if self.idle_pending {
            self.idle_pending = false;
            self.regs[(reg::ISR / 4) as usize] &= !bit::ISR_TC;
            self.shift = Some(Shift {
                data: None,
                end: Tick(at.0.saturating_add(d)),
            });
            return;
        }
        if let Some(data) = self.tx_fifo.pop_front() {
            self.shift = Some(Shift {
                data: Some(data & self.data_mask()),
                end: Tick(at.0.saturating_add(d)),
            });
            self.refresh();
        }
    }
    /// Derived from the SoC Stop mode and kernel mux, including after restore.
    pub fn set_stop_mode(&mut self, listening: bool) {
        self.stopped = listening;
    }
    pub fn stop_mode(&self) -> bool {
        self.stopped
    }
    fn wake_on(&mut self, source: u32) {
        if self.stopped
            && self.enabled_rx()
            && self.r(reg::CR1) & bit::CR1_UESM != 0
            && self.r(reg::CR3) & bit::CR3_WUS == source
        {
            self.regs[(reg::ISR / 4) as usize] |= bit::ISR_WUF;
        }
    }
    /// Separate from ordinary IRQs because direct EXTI lines can mask wakeup.
    pub fn wake_irq(&self) -> bool {
        self.r(reg::ISR) & bit::ISR_WUF != 0 && self.r(reg::CR3) & bit::CR3_WUFIE != 0
    }
    /// Wire input uses absolute host ticks. A gated receiver misses new starts,
    /// while in-flight peripheral work retains its remaining kernel cycles.
    pub fn skip_gated_interval(&mut self, now: Tick) {
        if now < self.now {
            return;
        }
        let dt = now.0 - self.now.0;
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
        self.discard_missed_starts(now);
        self.now = now;
    }
    fn discard_missed_starts(&mut self, now: Tick) {
        while self.rx.front().is_some_and(|r| r.at <= now) {
            self.rx.pop_front();
        }
    }
    fn start_rx(&mut self, at: Tick) {
        if self.rx.front().is_none_or(|r| r.at > at) {
            return;
        }
        // Host input and wake can share a tick with no intervening gated interval.
        if !self.clock_enabled || matches!(self.kernel_ratio, Some((_, 0))) {
            self.discard_missed_starts(at);
            return;
        }
        if self.rx_shift.is_some() {
            return;
        }
        let Some(d) = self.next_delay(true) else {
            return;
        };
        let r = self.rx.pop_front().unwrap();
        self.wake_on(bit::WUS_START);
        self.rx_shift = Some(RxShift {
            data: r.data & self.rx_word_mask(),
            errors: r.errors,
            end: Tick(at.0.saturating_add(d)),
            enabled_at_start: self.enabled_rx(),
        });
        self.refresh();
    }
    fn deliver(&mut self, data: u16, errors: u8) {
        if self.rx_fifo.len() == self.depth() {
            if self.r(reg::CR3) & bit::CR3_OVRDIS == 0 {
                self.regs[(reg::ISR / 4) as usize] |= bit::ISR_ORE
            }
            return;
        }
        self.wake_on(bit::WUS_RXNE);
        self.rx_fifo.push_back(data & self.rx_word_mask());
        self.regs[(reg::ISR / 4) as usize] |= u32::from(errors);
        self.refresh();
    }
    pub fn sync(&mut self, now: Tick) {
        self.sync_with_events(now);
    }

    /// Report scheduled activity without a second deadline scan on shared buses.
    pub fn sync_with_events(&mut self, now: Tick) -> bool {
        if now < self.now {
            return false;
        }
        let mut serviced = false;
        self.start_rx(self.now);
        loop {
            let tx = self.shift.map(|x| x.end);
            let rx = self.rx_shift.map(|x| x.end);
            let rx_start = if self.rx_shift.is_none() && self.duration().is_some() {
                self.rx.front().map(|r| Tick(r.at.0.max(self.now.0)))
            } else {
                None
            };
            let due = [tx, rx, rx_start, self.idle_due]
                .into_iter()
                .flatten()
                .min();
            let Some(t) = due else { break };
            if t > now {
                break;
            }
            serviced = true;
            self.now = t;
            if tx == Some(t) {
                let completed = self.shift.take().unwrap();
                if let Some(data) = completed.data {
                    self.tx.push(TxFrame { data, end: t });
                }
                self.start(t);
                if self.shift.is_none() && self.tx_fifo.is_empty() {
                    self.regs[(reg::ISR / 4) as usize] |= bit::ISR_TC
                }
            }
            if rx == Some(t) {
                let completed = self.rx_shift.take().unwrap();
                if completed.enabled_at_start && self.enabled_rx() {
                    self.deliver(completed.data, completed.errors);
                    self.idle_due = self.duration().map(|d| Tick(t.0.saturating_add(d)));
                }
            }
            self.start_rx(t);
            if rx == Some(t) && self.rx_shift.is_none() {
                self.id.end_burst(true);
            }
            if self.idle_due == Some(t) {
                self.idle_due = None;
                if self.rx_shift.is_none() {
                    self.regs[(reg::ISR / 4) as usize] |= bit::ISR_IDLE
                }
            }
            self.refresh();
        }
        self.now = now;
        self.start(now);
        self.start_rx(now);
        self.refresh();
        serviced
    }
    pub fn next_event(&self) -> Option<Tick> {
        [
            self.shift.map(|s| s.end),
            self.rx_shift.map(|s| s.end),
            if self.rx_shift.is_none() && self.duration().is_some() {
                self.rx.front().map(|r| Tick(r.at.0.max(self.now.0)))
            } else {
                None
            },
            self.idle_due,
        ]
        .into_iter()
        .flatten()
        .min()
    }
    pub fn read(&mut self, offset: u32, now: Tick) -> u32 {
        self.sync(now);
        if offset == reg::RDR {
            let v = self.rx_fifo.pop_front().unwrap_or(0);
            self.refresh();
            return u32::from(v);
        }
        self.config(offset).unwrap_or(0)
    }
    pub fn config(&self, offset: u32) -> Option<u32> {
        if offset > reg::PRESC
            || !offset.is_multiple_of(4)
            || self.cap().mask(offset) == 0 && !matches!(offset, reg::ISR | reg::RDR)
        {
            return None;
        }
        let mut value = self.r(offset);
        if offset == reg::ISR && self.cap().flow_control && !self.cts_high {
            value |= bit::ISR_CTS;
        }
        Some(value)
    }
    /// Side-effect-free register view, including the next received data item.
    pub fn peek(&self, offset: u32) -> Option<u32> {
        if offset == reg::RDR {
            return Some(self.rx_fifo.front().copied().unwrap_or(0) as u32);
        }
        self.config(offset)
    }
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32, now: Tick) {
        self.sync(now);
        if offset > reg::PRESC || !offset.is_multiple_of(4) {
            return;
        }
        let mask = self.writable_mask(offset);
        let written = value & lanes & mask;
        match offset {
            reg::TDR => {
                if lanes & mask != 0 {
                    if self.tx_fifo.len() < self.depth() {
                        self.tx_fifo
                            .push_back((written & self.data_mask() as u32) as u16);
                        self.regs[(reg::ISR / 4) as usize] &= !bit::ISR_TC;
                        self.start(now);
                    }
                    self.refresh();
                }
            }
            reg::ICR => {
                let clear = written & (0x1f | bit::ICR_CTSCF | bit::ICR_TCCF | bit::ICR_WUCF);
                self.regs[(reg::ISR / 4) as usize] &= !clear;
            }
            reg::RQR => {
                if written & bit::RQR_RXFRQ != 0 {
                    self.rx_fifo.clear()
                }
                if written & bit::RQR_TXFRQ != 0 {
                    self.tx_fifo.clear()
                }
                if written & !(bit::RQR_RXFRQ | bit::RQR_TXFRQ) != 0 {
                    self.unsupported = Some("USART request")
                }
                self.refresh();
            }
            reg::CR1 => {
                let old = self.r(reg::CR1);
                let mut new = merge(old, value, lanes, mask);
                if (old ^ new) & bit::CR1_FIFOEN != 0 && old & bit::CR1_UE != 0 {
                    new = (new & !bit::CR1_FIFOEN) | (old & bit::CR1_FIFOEN);
                    self.unsupported = Some("FIFOEN requires UE=0");
                }
                self.regs[(reg::CR1 / 4) as usize] = new;
                if old & bit::CR1_TE != 0 && new & bit::CR1_TE == 0 {
                    if self.shift.take().is_some() {
                        self.regs[(reg::ISR / 4) as usize] &= !bit::ISR_TC
                    }
                    self.id.end_burst(false);
                    self.idle_pending = false
                }
                if old & (bit::CR1_UE | bit::CR1_TE) != bit::CR1_UE | bit::CR1_TE
                    && self.enabled_tx()
                {
                    self.idle_pending = true
                }
                self.detect_unsupported();
                self.start(now);
                self.start_rx(now);
                self.refresh();
            }
            _ => {
                self.regs[(offset / 4) as usize] = merge(self.r(offset), value, lanes, mask);
                self.detect_unsupported();
                self.start(now);
                self.start_rx(now);
                self.refresh();
            }
        }
    }
    fn detect_unsupported(&mut self) {
        let a = self.r(reg::CR1);
        let b = self.r(reg::CR2);
        let c = self.r(reg::CR3);
        let reason = if !self.id.stop_wakeup()
            && (a & bit::CR1_UESM != 0 || c & (bit::CR3_WUS | bit::CR3_WUFIE) != 0)
        {
            Some("Stop wakeup")
        } else if b & bit::CR2_CLKEN != 0 {
            Some("synchronous mode")
        } else if c & bit::CR3_SCEN != 0 {
            Some("smartcard")
        } else if c & bit::CR3_IREN != 0 {
            Some("IrDA")
        } else if b & bit::CR2_LINEN != 0 {
            Some("LIN")
        } else if c & bit::CR3_HDSEL != 0 {
            Some("half duplex")
        } else if c & bit::CR3_DEM != 0 {
            Some("RS485 driver enable")
        } else if b & bit::CR2_ABREN != 0 {
            Some("auto baud")
        } else if b & bit::CR2_RTOEN != 0 {
            Some("receiver timeout")
        } else if !self.cap().flow_control
            && c & (bit::CR3_RTSE | bit::CR3_CTSE | bit::CR3_CTSIE) != 0
        {
            Some("hardware flow control")
        } else if (b & bit::CR2_STOP) >> 12 == 1 || (b & bit::CR2_STOP) >> 12 == 3 {
            Some("fractional stop bits")
        } else if self.cap().presc != 0 && self.r(reg::PRESC) & 15 > 11 {
            Some("reserved PRESC encoding")
        } else if !self.cap().lp && a & bit::CR1_OVER8 != 0 && self.r(reg::BRR) & 8 != 0 {
            Some("OVER8 BRR bit 3")
        } else if a & (bit::CR1_M1 | bit::CR1_M0) == bit::CR1_M1 | bit::CR1_M0 {
            Some("reserved word length")
        } else if a & !(bit::CR1_UE
            | bit::CR1_UESM
            | bit::CR1_RE
            | bit::CR1_TE
            | bit::CR1_IDLEIE
            | bit::CR1_RXNEIE
            | bit::CR1_TCIE
            | bit::CR1_TXEIE
            | bit::CR1_PEIE
            | bit::CR1_PCE
            | bit::CR1_M0
            | bit::CR1_M1
            | bit::CR1_OVER8
            | bit::CR1_FIFOEN
            | bit::CR1_TXFEIE
            | bit::CR1_RXFFIE
            | 1 << 9)
            != 0
        {
            Some("USART CR1 feature")
        } else if b & !bit::CR2_STOP != 0 {
            Some("USART CR2 feature")
        } else if c & !(bit::CR3_EIE
            | bit::CR3_CTSE
            | bit::CR3_RTSE
            | bit::CR3_CTSIE
            | bit::CR3_WUS
            | bit::CR3_WUFIE
            | bit::CR3_DMAR
            | bit::CR3_DMAT
            | bit::CR3_OVRDIS
            | bit::CR3_TXFTIE
            | bit::CR3_RXFTIE
            | 7 << 25
            | 7 << 29)
            != 0
        {
            Some("USART CR3 feature")
        } else {
            None
        };
        if reason.is_some() {
            self.unsupported = reason
        }
    }
    pub fn unsupported(&self) -> Option<&'static str> {
        self.unsupported
    }
    /// The kernel may run faster than HCLK or from an asynchronous crystal.
    /// Zero kernel Hz suspends new frames. The SoC must rebind these clocks on restore.
    pub fn set_kernel_ratio(&mut self, hclk: u32, kernel: u32) {
        self.kernel_ratio = Some((hclk, kernel));
    }
    /// Like APB divider changes, the new instance-held ratio applies to frames
    /// starting after the change. A frame already on the wire keeps its deadline.
    pub fn set_kernel_clock(&mut self, cpu_cycles: u64, kernel_cycles: u64, now: Tick)
    where
        I: KernelClock,
    {
        self.sync(now);
        self.kernel_ratio = None;
        self.apb = 1;
        self.id.set_ratio(cpu_cycles, kernel_cycles);
        self.start(now);
        self.start_rx(now);
    }
    pub fn set_apb_divider(&mut self, div: u32, now: Tick) {
        self.sync(now);
        self.kernel_ratio = None;
        self.apb = div.max(1);
        self.start(now);
        self.start_rx(now)
    }
    pub fn set_clock_enabled(&mut self, enabled: bool, now: Tick) {
        self.sync(now);
        self.clock_enabled = enabled;
        if enabled {
            self.start(now);
            self.start_rx(now)
        }
        self.refresh()
    }
    pub fn take_tx(&mut self) -> Vec<TxFrame> {
        std::mem::take(&mut self.tx)
    }
    /// A system reset drops USART state but leaves host frames already on the wire queued.
    pub fn inherit_wire_input(&mut self, previous: &mut Self) {
        self.rx = std::mem::take(&mut previous.rx);
    }
    pub fn tx_enabled(&self) -> bool {
        self.clock_enabled && self.enabled_tx()
    }
    pub fn rx_enabled(&self) -> bool {
        self.enabled_rx()
    }
    pub fn inject_rx(&mut self, data: u16, now: Tick) {
        self.sync(now);
        if self.enabled_rx() {
            self.wake_on(bit::WUS_START);
            self.deliver(data, 0)
        }
    }
    pub fn push_rx(&mut self, data: u16, at: Tick) -> bool {
        self.push_rx_with_errors(data, 0, at)
    }
    pub fn push_rx_error(
        &mut self,
        data: u16,
        error: mimop_core::fault::UartLineError,
        at: Tick,
    ) -> bool {
        use mimop_core::fault::UartLineError;
        let (data, errors) = match error {
            UartLineError::Framing => (data, bit::ISR_FE),
            UartLineError::Noise => (data, bit::ISR_NE),
            UartLineError::Break => (0, bit::ISR_FE),
            UartLineError::Parity => (
                data,
                if self.r(reg::CR1) & bit::CR1_PCE != 0 {
                    bit::ISR_PE
                } else {
                    0
                },
            ),
        };
        self.push_rx_with_errors(data, errors as u8, at)
    }
    fn push_rx_with_errors(&mut self, data: u16, errors: u8, at: Tick) -> bool {
        if self.rx.len() + usize::from(self.rx_shift.is_some()) >= 512 {
            return false;
        }
        let pos = self
            .rx
            .iter()
            .position(|r| r.at > at)
            .unwrap_or(self.rx.len());
        self.rx.insert(
            pos,
            PendingRx {
                data: data & 0x1ff,
                errors,
                at,
            },
        );
        self.start_rx(self.now);
        true
    }
    pub fn bind_cts(&mut self, high: bool) {
        self.cts_high = high;
    }
    pub fn sample_cts(&mut self, high: bool, now: Tick) -> bool {
        if self.cts_high == high {
            return false;
        }
        if self.r(reg::CR3) & bit::CR3_CTSE == 0 || !self.clock_enabled {
            self.cts_high = high;
            return false;
        }
        self.sync(now);
        self.cts_high = high;
        self.regs[(reg::ISR / 4) as usize] |= bit::ISR_CTSIF;
        self.start(now);
        true
    }
    // RM0433 §48.5.20 p.2060. FIFO thresholds do not affect RTS.
    pub fn rts_high(&self) -> Option<bool> {
        (self.r(reg::CR3) & bit::CR3_RTSE != 0 && self.enabled_rx())
            .then(|| self.rx_fifo.len() == self.depth())
    }
    pub fn cts_irq(&self) -> bool {
        self.r(reg::CR3) & bit::CR3_CTSIE != 0 && self.r(reg::ISR) & bit::ISR_CTSIF != 0
    }
    /// SoCs with `flow_control` must OR this with [Self::cts_irq].
    pub fn irq_line(&self) -> bool {
        let a = self.r(reg::CR1);
        let c = self.r(reg::CR3);
        let s = self.r(reg::ISR);
        (a & bit::CR1_TXEIE != 0 && s & bit::ISR_TXE != 0)
            || (a & bit::CR1_TCIE != 0 && s & bit::ISR_TC != 0)
            || (a & bit::CR1_RXNEIE != 0 && s & (bit::ISR_RXNE | bit::ISR_ORE) != 0)
            || (a & bit::CR1_IDLEIE != 0 && s & bit::ISR_IDLE != 0)
            || (a & bit::CR1_PEIE != 0 && s & bit::ISR_PE != 0)
            || (a & bit::CR1_TXFEIE != 0 && s & bit::ISR_TXFE != 0)
            || (a & bit::CR1_RXFFIE != 0 && s & bit::ISR_RXFF != 0)
            || (c & bit::CR3_TXFTIE != 0 && s & bit::ISR_TXFT != 0)
            || (c & bit::CR3_RXFTIE != 0 && s & bit::ISR_RXFT != 0)
            || (c & bit::CR3_EIE != 0 && s & (bit::ISR_ORE | bit::ISR_FE | bit::ISR_NE) != 0)
    }
    pub fn tx_dma_request(&self) -> bool {
        self.r(reg::CR3) & bit::CR3_DMAT != 0 && self.r(reg::ISR) & bit::ISR_TXE != 0
    }
    pub fn rx_dma_request(&self) -> bool {
        self.r(reg::CR3) & bit::CR3_DMAR != 0 && self.r(reg::ISR) & bit::ISR_RXNE != 0
    }
    /// Additional invariants for SoCs whose serialized clock source lives in RCC.
    pub fn valid_kernel_state(&self, now: Tick, enabled: bool) -> bool {
        self.valid_saved_state()
            && self.now == now
            && self.clock_enabled == enabled
            && self.apb == 1
            && self.tx_fifo.len() <= self.depth()
            && self.rx_fifo.len() <= self.depth()
            && self.shift.is_none_or(|s| s.end > now)
            && self.rx_shift.is_none_or(|s| s.end > now)
            && self.idle_due.is_none_or(|t| t > now)
            && self
                .rx
                .iter()
                .zip(self.rx.iter().skip(1))
                .all(|(a, b)| a.at <= b.at)
            && [
                reg::CR1,
                reg::CR2,
                reg::CR3,
                reg::BRR,
                reg::GTPR,
                reg::RTOR,
                reg::PRESC,
            ]
            .into_iter()
            .all(|off| self.r(off) & !self.cap().mask(off) == 0)
    }
    pub fn valid_saved_state(&self) -> bool {
        self.apb != 0
            && self.tx_fifo.len() <= 8
            && self.rx_fifo.len() <= 8
            && self.rx.iter().all(|r| r.errors & !7 == 0)
            && self.rx_shift.is_none_or(|r| r.errors & !7 == 0)
    }
    pub fn reset(&mut self) {
        let id = self.id;
        let tx = std::mem::take(&mut self.tx);
        let rx = std::mem::take(&mut self.rx);
        let now = self.now;
        let apb = self.apb;
        let ratio = self.kernel_ratio;
        let cts = self.cts_high;
        let clock = self.clock_enabled;
        *self = Self::new(id);
        self.id.end_burst(false);
        self.id.end_burst(true);
        self.tx = tx;
        self.rx = rx;
        self.now = now;
        self.apb = apb;
        self.kernel_ratio = ratio;
        self.cts_high = cts;
        self.clock_enabled = clock;
    }
}
impl<I: UsartV2Instance> mimop_core::state::RestoreState for UsartV2<I> {
    fn validate_restored(&self) -> Result<(), mimop_core::state::StateError> {
        if self.valid_saved_state() {
            Ok(())
        } else {
            Err(mimop_core::state::StateError::InvalidState(
                "UsartV2 state".into(),
            ))
        }
    }
    fn rebuild_caches(&mut self) {}
}
