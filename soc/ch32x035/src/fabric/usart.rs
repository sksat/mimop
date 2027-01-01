//! USART, RM §§14.2–14.3 and 14.10. Deadlines are absolute HCLK cycles.
use super::*;
const CTS: u32 = 512;
const LBD: u32 = 256;
const CTSE: u32 = 512;
const RTSE: u32 = 256;
const LIN: u32 = 16384;
const SBK: u32 = 1;
const RWU: u32 = 2;
const WAKE: u32 = 2048;
const CLKEN: u32 = 2048;
const CPOL: u32 = 1024;
const CPHA: u32 = 512;
const LBCL: u32 = 256;
const SCEN: u32 = 32;
const NACK: u32 = 16;
const IREN: u32 = 2;
const IRLP: u32 = 4;
const HDSEL: u32 = 8;
const STATR: u32 = 0;
pub(super) const DATAR: u32 = 4;
const BRR: u32 = 8;
const CTLR1: u32 = 12;
const CTLR2: u32 = 16;
const CTLR3: u32 = 20;
const NE: u32 = 4;
const FE: u32 = 2;
const ORE: u32 = 8;
const IDLE: u32 = 16;
const RXNE: u32 = 32;
const TC: u32 = 64;
const TXE: u32 = 128;
const RE: u32 = 4;
const TE: u32 = 8;
const UE: u32 = 1 << 13;
const DMAT: u32 = 128;
const DMAR: u32 = 64;
const EIE: u32 = 1;
const RXNEIE: u32 = 32;
const IRQ_MASK: u32 = TXE | TC | RXNE | IDLE;
const PE: u32 = 1;
const FORMAT: u32 = 0x1600;
const CONTROL: u32 = SBK | RWU | WAKE | FORMAT | 256 | UE | TE | RE | IRQ_MASK;
pub(super) const BASE: [u32; 4] = [0x40013800, 0x40004400, 0x40004800, 0x40004c00];
const IRQ: [u8; 4] = [32, 39, 42, 43];

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Frame {
    next: u64,
    bit: u8,
    data: u16,
    period: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Usart {
    status: u32,
    seen: u32,
    ctl: u32,
    ctl3: u32,
    gpr: u32,
    clock_edge: Option<u64>,
    ck_high: bool,
    nack_end: Option<u64>,
    baud: u32,
    tdr: Option<u16>,
    rdr: u16,
    ctl2: u32,
    tx: Option<Frame>,
    rx: Option<Frame>,
    paused: Option<u64>,
    preamble: Option<u64>,
    idle: Option<u64>,
    samples: u8,
    votes: u8,
    noisy: bool,
    last_high: bool,
    half: bool,
    sampled: u16,
    cts: Option<bool>,
    low_due: Option<u64>,
    break_end: Option<u64>,
    sir_end: Option<u64>,
    sir_zero: bool,
}

impl Default for Usart {
    fn default() -> Self {
        Self {
            status: TXE | TC,
            seen: 0,
            ctl: 0,
            ctl3: 0,
            gpr: 0,
            clock_edge: None,
            ck_high: false,
            nack_end: None,
            baud: 0,
            tdr: None,
            rdr: 0,
            ctl2: 0,
            tx: None,
            rx: None,
            paused: None,
            preamble: None,
            idle: None,
            samples: 0,
            votes: 0,
            noisy: false,
            last_high: false,
            half: false,
            sampled: 0,
            cts: None,
            low_due: None,
            break_end: None,
            sir_end: None,
            sir_zero: false,
        }
    }
}

impl Usart {
    pub(super) fn cts_enabled(&self) -> bool {
        self.ctl3 & CTSE != 0
    }
    pub(super) fn rts(&self) -> bool {
        self.ctl3 & RTSE != 0
    }
    fn format(&self) -> Format {
        let parity = self.ctl & 1024 != 0;
        Format {
            data: 8 + u8::from(self.ctl & 4096 != 0) - u8::from(parity),
            odd: parity.then_some(self.ctl & 512 != 0),
            stop_halves: [2, 1, 4, 3][(self.ctl2 >> 12 & 3) as usize],
        }
    }

    pub(super) fn request(&self, tx: bool) -> bool {
        self.ctl & UE != 0
            && if tx {
                self.ctl & TE != 0 && self.ctl3 & DMAT != 0 && self.status & TXE != 0
            } else {
                self.ctl & RE != 0 && self.ctl3 & DMAR != 0 && self.status & RXNE != 0
            }
    }

    pub(super) fn valid(&self, cycles: u64, clock: bool) -> bool {
        let now = self.paused.unwrap_or(cycles);
        if now > cycles
            || self.paused.is_some()
                != (!clock
                    && (self.tx.is_some()
                        || self.preamble.is_some()
                        || self.break_end.is_some()
                        || self.clock_edge.is_some()
                        || self.nack_end.is_some()))
        {
            return false;
        }

        self.ctl & !CONTROL == 0
            && self
                .sir_end
                .is_none_or(|t| self.tx.is_some() && t >= now && t - now <= 65535)
            && self.samples <= 2
            && self.votes <= self.samples
            && self.gpr <= 65535
            && self
                .clock_edge
                .is_none_or(|t| t >= now && self.gpr & 31 != 0 && t - now <= 31)
            && self.nack_end.is_none_or(|t| t >= now && t - now <= 65535)
            && self.ctl2 & !0x7f6f == 0
            && self.ctl3 & !(EIE | DMAT | DMAR | HDSEL | 0x700 | SCEN | NACK | IREN | IRLP) == 0
            && (self.baud == 0 || (16..=65535).contains(&self.baud))
            && (self.status | self.seen) & !(IRQ_MASK | PE | FE | NE | ORE | CTS | LBD) == 0
            && self.tdr.is_none() == (self.status & TXE != 0)
            && self.tx.iter().chain(&self.rx).all(|f| {
                f.bit < self.format().len()
                    && (16..=65535).contains(&f.period)
                    && f.next >= now
                    && f.next - now <= f.period
            })
            && self
                .preamble
                .is_none_or(|t| t >= now && t - now <= 267 * 65535)
            && self.idle.is_none_or(|t| t >= now && t - now <= 786420)
    }

    fn gate(&mut self, cycles: u64, clock: bool) {
        if clock {
            if let Some(start) = self.paused.take() {
                let elapsed = cycles - start;
                if let Some(f) = &mut self.tx {
                    f.next += elapsed
                }
                for t in [&mut self.clock_edge, &mut self.nack_end, &mut self.sir_end]
                    .into_iter()
                    .flatten()
                {
                    *t += elapsed
                }
                if let Some(t) = &mut self.break_end {
                    *t += elapsed;
                }
                if let Some(t) = &mut self.preamble {
                    *t += elapsed
                }
            }
        } else if self.tx.is_some()
            || self.preamble.is_some()
            || self.break_end.is_some()
            || self.clock_edge.is_some()
            || self.nack_end.is_some()
        {
            self.paused.get_or_insert(cycles);
        }
    }

    pub(super) fn due(&self) -> u64 {
        if self.paused.is_some() {
            return u64::MAX;
        }
        self.tx
            .iter()
            .chain(&self.rx)
            .map(|f| f.next)
            .chain(self.break_end)
            .chain(self.sir_end)
            .chain(self.low_due)
            .chain(self.clock_edge)
            .chain(self.nack_end)
            .chain(self.idle)
            .chain(self.preamble)
            .min()
            .unwrap_or(u64::MAX)
    }

    fn irq(&self) -> bool {
        self.ctl & UE != 0
            && (self.status & CTS != 0 && self.ctl3 & 1024 != 0
                || self.status & LBD != 0 && self.ctl2 & 64 != 0
                || self.status & self.ctl & IRQ_MASK != 0
                || self.status & PE != 0 && self.ctl & 256 != 0
                || self.status & ORE != 0 && self.ctl & RXNEIE != 0
                || self.status & (ORE | FE | NE) != 0 && self.ctl3 & EIE != 0)
    }

    fn ir_held(&self) -> bool {
        self.ctl3 & (IREN | IRLP) == IREN | IRLP && self.gpr & 255 == 0
    }

    fn start(&mut self, now: u64) {
        if self.ir_held() || self.ctl3 & IREN != 0 && self.rx.is_some() {
            return;
        }
        if self.break_end.is_some() || self.ctl3 & CTSE != 0 && self.cts == Some(true) {
            return;
        }
        if self.ctl & SBK != 0
            && self.ctl & (UE | TE) == UE | TE
            && self.tx.is_none()
            && self.preamble.is_none()
            && self.baud >= 16
        {
            let bits = if self.ctl2 & LIN != 0 {
                13
            } else {
                u64::from(self.format().stop()) + 1
            };
            self.break_end = Some(now + bits * u64::from(self.baud));
            self.status &= !TC;
            return;
        }
        if self.tx.is_none()
            && self.preamble.is_none()
            && self.ctl & (UE | TE) == UE | TE
            && self.baud >= 16
            && let Some(data) = self.tdr.take()
        {
            self.status |= TXE;
            self.status &= !TC;
            self.half = false;
            self.sampled = 0;
            self.tx = Some(Frame {
                data: self.format().encode(data),
                bit: 0,
                next: now + self.baud as u64,
                period: self.baud as u64,
            });
            self.sir_pulse(now);
        }
    }

    fn sir_pulse(&mut self, now: u64) {
        if self.ctl3 & IREN == 0 {
            return;
        }
        let Some(f) = &self.tx else { return };
        let zero = f.bit < self.format().stop() && (f.data << 1) & (1 << f.bit) == 0;
        let width = if self.ctl3 & IRLP == 0 {
            3 * f.period / 16
        } else {
            3 * u64::from(self.gpr & 255)
        };
        self.sir_end = zero.then_some(now + width.min(f.period));
    }

    fn ck(&self) -> Option<bool> {
        if self.ctl2 & CLKEN == 0 || self.ctl & (UE | TE) != UE | TE {
            return None;
        }
        if self.ctl3 & SCEN != 0 {
            return self.clock_edge.map(|_| self.ck_high);
        }
        let pulse = self.tx.as_ref().is_some_and(|f| {
            f.bit > 0
                && f.bit < self.format().stop() - u8::from(self.ctl2 & LBCL != 0)
                && self.half == (self.ctl2 & CPHA != 0)
        });
        Some((self.ctl2 & CPOL != 0) ^ pulse)
    }
    fn output(&self) -> Option<bool> {
        if self.break_end.is_some() || self.nack_end.is_some() {
            return Some(false);
        }
        if self.ctl3 & IREN != 0 && self.tx.is_some() {
            return Some(self.sir_end.is_none());
        }
        if let Some(f) = &self.tx {
            Some(f.bit >= self.format().stop() || (f.data << 1) & (1 << f.bit) != 0)
        } else {
            (self.ctl & (UE | TE) == UE | TE).then_some(true)
        }
    }

    fn input(&mut self, now: u64, level: Option<bool>) {
        if let Some(high) = level
            && self.ctl & (UE | RE) == UE | RE
            && self.baud >= 16
        {
            if self.ctl3 & IREN != 0 && self.last_high && !high {
                self.sir_zero = true;
            }
            if high {
                self.low_due = None;
            }
            if self.ctl2 & LIN != 0 && self.last_high && !high {
                self.low_due =
                    Some(now + u64::from(self.baud) * (10 + u64::from(self.ctl2 & 32 != 0)));
            }
            if (self.ctl2 & CLKEN == 0 || self.ctl3 & SCEN != 0)
                && self.last_high
                && !high
                && self.rx.is_none()
            {
                let period = self.baud as u64;
                self.idle = None;
                self.samples = 0;
                self.votes = 0;
                self.noisy = false;
                self.rx = Some(Frame {
                    data: 0,
                    bit: 0,
                    next: now + period / 2 - period / 16,
                    period,
                });
            }
            self.last_high = high;
        } else {
            self.rx = None;
            self.idle = None;
            self.sir_zero = false;
            self.last_high = false;
            self.low_due = None;
        }
    }

    fn event(&mut self, now: u64) -> bool {
        let fmt = self.format();
        let mut changed = false;
        if self.sir_end == Some(now) {
            self.sir_end = None;
            changed = true;
        }
        if self.clock_edge == Some(now) {
            self.ck_high = !self.ck_high;
            self.clock_edge = Some(now + u64::from(self.gpr & 31));
            changed = true;
        }
        if self.nack_end == Some(now) {
            self.nack_end = None;
            changed = true
        }
        if self.low_due == Some(now) {
            self.low_due = None;
            self.status |= LBD;
        }
        if self.break_end == Some(now) {
            self.ctl &= !SBK;
            self.break_end = None;
            self.preamble =
                Some(now + (u64::from(fmt.stop_halves) * u64::from(self.baud)).div_ceil(2));
            return true;
        }
        if self.preamble == Some(now) {
            self.preamble = None;
            self.start(now);
            if self.tx.is_none() && self.break_end.is_none() {
                self.status |= TC
            }
            return true;
        }
        if self.idle == Some(now) {
            if self.ctl & WAKE == 0 {
                self.ctl &= !RWU;
            }
            if self.ctl & RWU == 0 {
                self.status |= IDLE;
            }
            self.idle = None
        }
        if let Some(f) = &mut self.rx
            && f.next == now
        {
            let spacing = f.period / 16;
            self.votes += u8::from(self.last_high && !self.sir_zero);
            if self.samples < 2 {
                self.samples += 1;
                f.next += spacing;
                return changed;
            }
            self.sir_zero = false;
            self.samples = 0;
            let votes = std::mem::take(&mut self.votes);
            self.noisy |= matches!(votes, 1 | 2);
            let high = votes >= 2;
            if f.bit == 0 && high {
                self.rx = None
            } else if f.bit == fmt.stop() {
                if self.ctl & (RWU | WAKE) == RWU | WAKE
                    && f.data & (1 << (fmt.data - 1)) != 0
                    && u32::from(f.data) & 15 == self.ctl2 & 15
                {
                    self.ctl &= !RWU;
                }
                if self.ctl & RWU == 0 {
                    if self.noisy {
                        self.status |= NE;
                    }
                    if !high {
                        self.status |= FE
                    }
                    if self.status & RXNE != 0 {
                        self.status |= ORE
                    } else {
                        if fmt.encode(f.data) != f.data {
                            self.status |= PE;
                            if self.ctl3 & (SCEN | NACK) == SCEN | NACK {
                                self.nack_end = Some(now + f.period);
                                changed = true;
                            }
                        }
                        self.rdr = f.data & ((1 << fmt.data) - 1);
                        self.status |= RXNE
                    }
                }
                self.idle = Some(now + fmt.duration(f.period));
                self.rx = None;
            } else {
                if f.bit > 0 && high {
                    f.data |= 1 << (f.bit - 1)
                }
                f.bit += 1;
                f.next -= 2 * spacing;
                f.next += if f.bit == fmt.stop() && fmt.stop_halves == 1 {
                    f.period - f.period / 4
                } else {
                    f.period
                };
            }
        }
        if self.ctl3 & IREN != 0 && self.rx.is_none() && self.tdr.is_some() && self.tx.is_none() {
            self.start(now);
            changed |= self.tx.is_some();
        }
        if let Some(f) = &mut self.tx
            && f.next == now
        {
            if self.ctl3 & SCEN == 0 && self.ctl2 & CLKEN != 0 && f.bit < fmt.stop() {
                if f.bit == 0 || self.half {
                    f.bit += 1;
                    self.half = false;
                } else {
                    self.half = true;
                }
                if f.bit < fmt.stop() {
                    if self.ctl & RE != 0 && self.half == (self.ctl2 & CPHA != 0) && self.last_high
                    {
                        self.sampled |= 1 << (f.bit - 1);
                    }
                    f.next += if self.half {
                        f.period - f.period / 2
                    } else {
                        f.period / 2
                    };
                } else {
                    if self.ctl & RE != 0 {
                        if self.status & RXNE != 0 {
                            self.status |= ORE;
                        } else {
                            if fmt.encode(self.sampled) != self.sampled {
                                self.status |= PE;
                            }
                            self.rdr = self.sampled & ((1 << fmt.data) - 1);
                            self.status |= RXNE;
                        }
                    }
                    f.next += if fmt.stop_halves == 1 {
                        f.period.div_ceil(2)
                    } else {
                        f.period
                    };
                }
                return true;
            }
            if f.bit + 1 == fmt.len() {
                self.tx = None;
                if self.ctl3 & SCEN != 0 && self.gpr >> 8 != 0 {
                    self.preamble = Some(now + u64::from(self.gpr >> 8) * u64::from(self.baud));
                    return true;
                }
                self.start(now);
                if self.tx.is_none() && self.tdr.is_none() && self.break_end.is_none() {
                    self.status |= TC
                }
            } else {
                f.bit += 1;
                f.next += if f.bit + 1 == fmt.len() && fmt.stop_halves % 2 == 1 {
                    f.period.div_ceil(2)
                } else {
                    f.period
                };
                self.sir_pulse(now);
            }
            return true;
        }
        changed || self.ctl3 & RTSE != 0
    }

    pub(super) fn access(&mut self, now: u64, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or(0);
        let enabled = self.ctl & (UE | TE) == UE | TE;
        if w.is_some()
            && (self.tx.is_some() || self.rx.is_some())
            && (a == CTLR1 && (v ^ self.ctl) & FORMAT != 0 || a == CTLR2 && v != self.ctl2)
        {
            return Err("USART format changed during frame".into());
        }
        if let Some(v) = w {
            let ctl2 = if a == CTLR2 { v } else { self.ctl2 };
            let ctl3 = if a == CTLR3 { v } else { self.ctl3 };
            let gpr = if a == 24 { v } else { self.gpr };
            if (ctl3 & (IREN | HDSEL | SCEN)).count_ones() > 1
                || ctl3 & SCEN != 0 && ctl2 & LIN != 0
                || ctl3 & IREN != 0
                    && (ctl2 & (LIN | CLKEN | 0x3000) != 0 || ctl3 & IRLP == 0 && gpr & 255 > 1)
            {
                return Err("unsupported smart card or IrDA configuration".into());
            }
        }
        let reg = match a {
            24 if v <= 65535 => &mut self.gpr,
            STATR if v <= 0xffff => {
                if w.is_none() {
                    self.seen = self.status
                } else {
                    self.status &= v | !(TC | RXNE | CTS | LBD)
                }
                return Ok(self.status);
            }
            DATAR if v < (1 << self.format().data.max(8)) => {
                if w.is_some() {
                    self.tdr = Some(v as u16);
                    self.status &= !(TXE | (self.seen & TC));
                    self.start(now);
                } else {
                    self.status &= !(RXNE | (self.seen & (PE | FE | NE | ORE | IDLE)))
                }
                self.seen = 0;
                return Ok(self.rdr as u32);
            }
            BRR if v == 0 || (16..=65535).contains(&v) => &mut self.baud,
            CTLR1 if v & !CONTROL == 0 => &mut self.ctl,
            CTLR2
                if v & !0x7f6f == 0
                    && (v & LIN == 0 || v & CLKEN == 0 && self.ctl3 & HDSEL == 0)
                    && (w.is_none()
                        || (self.ctl3 & HDSEL == 0 || v & CLKEN == 0)
                            && (self.ctl & (TE | RE) == 0 || (v ^ self.ctl2) & 0x700 == 0)) =>
            {
                &mut self.ctl2
            }
            CTLR3
                if v & !(EIE | DMAT | DMAR | HDSEL | 0x700 | SCEN | NACK | IREN | IRLP) == 0
                    && (v & HDSEL == 0 || self.ctl2 & (CLKEN | LIN) == 0) =>
            {
                &mut self.ctl3
            }
            _ => return Err(format!("unsupported USART +{a:#x} bits {v:#x}")),
        };
        if let Some(value) = w {
            *reg = value
        }
        let result = *reg;
        if w.is_some() && matches!(a, CTLR1 | CTLR2 | CTLR3 | 24) {
            if self.ctl3 & SCEN != 0
                && self.ctl2 & CLKEN != 0
                && self.ctl & UE != 0
                && self.gpr & 31 != 0
            {
                if self.clock_edge.is_none() || a == 24 {
                    self.clock_edge = Some(now + u64::from(self.gpr & 31));
                }
            } else {
                self.clock_edge = None;
                self.ck_high = false;
            }
        }
        if !enabled && self.ctl & (UE | TE) == UE | TE && self.baud >= 16 && self.tx.is_none() {
            self.preamble = Some(now + self.format().duration(self.baud as u64));
            self.status &= !TC;
        }
        if w.is_some() {
            self.start(now)
        }
        Ok(result)
    }
}

impl Fabric {
    pub(super) fn serial_clocked(&self) -> bool {
        self.apb2 & rcc_afio::USART1EN != 0 || self.apb1 & (7 << 17) != 0
    }
    pub(super) fn clocked(&self, i: usize) -> bool {
        if i == 0 {
            self.apb2 & !self.rst2 & rcc_afio::USART1EN != 0
        } else {
            self.apb1 & !self.rst1 & (1 << (16 + i)) != 0
        }
    }

    // RM §8.3.2.1, (TX bank, TX pin, RX bank, RX pin)
    pub(super) fn pins(pcfr: u32, i: usize) -> (usize, usize, usize, usize) {
        match i {
            0 => match pcfr >> 5 & 3 {
                1 => (0, 10, 0, 11),
                3 => (0, 7, 1, 2),
                _ => (1, 10, 1, 11),
            },
            1 => match pcfr >> 7 & 7 {
                0 => (0, 2, 0, 3),
                1 => (0, 20, 0, 19),
                3 => (2, 0, 2, 1),
                _ => (0, 15, 0, 16),
            },
            2 => match pcfr >> 10 & 3 {
                0 => (1, 3, 1, 4),
                1 => (2, 18, 2, 19),
                2 => (0, 18, 1, 14),
                _ => (1, 16, 1, 17),
            },
            _ => match pcfr >> 12 & 7 {
                0 => (1, 0, 1, 1),
                1 => (0, 5, 0, 9),
                2 => (2, 16, 2, 17),
                3 => (1, 9, 0, 10),
                4 | 6 => (1, 13, 2, 19),
                _ => (2, 17, 2, 16),
            },
        }
    }

    pub(super) fn flow_pads(pcfr: u32, i: usize) -> (usize, usize) {
        match i {
            0 => [(64, 65), (64, 65), (9, 8), (13, 14)][(pcfr >> 5 & 3) as usize],
            1 => [
                (0, 1),
                (1, 2),
                (17, 21),
                (50, 51),
                (17, 51),
                (17, 51),
                (17, 51),
                (17, 51),
            ][(pcfr >> 7 & 7) as usize],
            2 => [(30, 31), (30, 31), (3, 4), (42, 43)][(pcfr >> 10 & 3) as usize],
            _ => [
                (39, 8),
                (7, 45),
                (39, 8),
                (14, 13),
                (5, 6),
                (39, 8),
                (5, 6),
                (39, 8),
            ][(pcfr >> 12 & 7) as usize],
        }
    }
    pub(super) fn ck_pad(pcfr: u32, i: usize) -> usize {
        match i {
            0 => [33, 33, 29, 36][(pcfr >> 5 & 3) as usize],
            1 => [4, 23, 22, 44, 22, 22, 22, 22][(pcfr >> 7 & 7) as usize],
            2 => [29, 29, 32, 72][(pcfr >> 10 & 3) as usize],
            _ => [26, 6, 26, 32, 8, 26, 8, 26][(pcfr >> 12 & 7) as usize],
        }
    }
    fn connected(&self, i: usize, bank: usize) -> bool {
        let gates = AFIOEN | (IOPAEN << bank);
        self.clocked(i) && self.apb2 & !self.rst2 & gates == gates
    }

    pub(super) fn serial_drives(&self) -> Result<[[Option<bool>; 24]; 3], String> {
        let mut drives = [[None; 24]; 3];
        for i in 0..4 {
            let u = &self.serial[i];
            if u.ctl3 & RTSE != 0 && u.ctl & (UE | RE) == UE | RE {
                let pad = Self::flow_pads(self.pcfr, i).1;
                let (b, p) = (pad / 24, pad % 24);
                if self.connected(i, b) && self.gpio[b].af_output(p) {
                    drives[b][p] = Some(u.status & RXNE != 0);
                }
            }
            if self.clocked(i)
                && let Some(ck) = self.serial[i].ck()
            {
                let pad = Self::ck_pad(self.pcfr, i);
                if pad == 72 {
                    return Err("USART3 CK unavailable".into());
                }
                let (b, p) = (pad / 24, pad % 24);
                if self.connected(i, b) && self.gpio[b].af_output(p) {
                    drives[b][p] = Some(ck);
                }
            }
            let (b, p, _, _) = Self::pins(self.pcfr, i);
            if self.connected(i, b) && self.gpio[b].af_output(p) {
                drives[b][p] = self.serial[i]
                    .output()
                    .map(|v| v ^ (u.ctl3 & IREN != 0))
                    .filter(|&high| !high || self.gpio[b].mode(p) & 4 == 0)
            }
        }
        Ok(drives)
    }

    pub(super) fn sample_inputs(&mut self) -> bool {
        let mut started = false;
        for i in 0..4 {
            let (tb, tp, b, p) = Self::pins(self.pcfr, i);
            let half = self.serial[i].ctl3 & (HDSEL | SCEN) != 0;
            let (b, p) = if half { (tb, tp) } else { (b, p) };
            let level = (self.connected(i, b)
                && (self.gpio[b].input(p) || half && self.gpio[b].af_output(p)))
            .then_some(self.pads[b][p].high);
            let clock = self.clocked(i);
            self.serial[i].gate(self.cycles, clock);
            let u = &mut self.serial[i];
            let ir = u.ctl3 & IREN != 0;
            if u.ctl3 & SCEN != 0
                && level == Some(false)
                && u.tx.as_ref().is_some_and(|f| f.bit >= u.format().stop())
            {
                u.status |= FE
            }
            let level = if u.ir_held()
                || (u.ctl3 & SCEN != 0 || ir) && (u.tx.is_some() || u.nack_end.is_some())
            {
                None
            } else {
                level
            };
            u.input(self.cycles, level);
            if self.serial[i].ctl3 & CTSE != 0 && clock {
                let pad = Self::flow_pads(self.pcfr, i).0;
                let high = self.pads[pad / 24][pad % 24].high;
                let u = &mut self.serial[i];
                if u.cts.replace(high) == Some(!high) {
                    u.status |= CTS;
                    if !high && u.tdr.is_some() {
                        u.start(self.cycles);
                        started = true;
                    }
                }
            } else {
                self.serial[i].cts = None;
            }
        }
        started
    }

    pub(crate) fn serial_events(&mut self) -> Result<(), String> {
        let mut changed = false;
        if self.serial_clocked() {
            for u in &mut self.serial {
                if u.paused.is_none() {
                    changed |= u.event(self.cycles)
                }
            }
        }
        if changed || self.tim.iter().any(|t| t.enabled() || t.braking()) {
            self.resolve()?
        }
        Ok(())
    }

    pub(super) fn serial_schedule(&self, p: &mut Pfic) {
        if !self.serial_clocked() {
            p.release_lines((1 << 32) | (1 << 39) | (3 << 42));
            return;
        }
        for (i, u) in self.serial.iter().enumerate() {
            p.line(IRQ[i], self.clocked(i) && u.irq());
        }
    }
}

impl Fabric {
    pub(crate) fn console_format(&self) -> Format {
        self.serial[0].format()
    }
    pub(crate) fn uart_period(&self, bank: usize, pin: usize, tx: bool) -> Option<u64> {
        self.serial.iter().enumerate().find_map(|(i, u)| {
            let (tb, tp, rb, rp) = Self::pins(self.pcfr, i);
            let connected = if tx {
                (tb, tp) == (bank, pin) && self.gpio[bank].af_output(pin) && u.ctl & TE != 0
            } else {
                (rb, rp) == (bank, pin) && self.gpio[bank].input(pin) && u.ctl & RE != 0
            };
            (connected && self.connected(i, bank) && u.ctl & UE != 0 && u.baud >= 16)
                .then(|| self.div() * u64::from(u.baud))
        })
    }
}
