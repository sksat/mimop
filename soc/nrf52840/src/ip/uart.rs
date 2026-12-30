use super::{serial::*, *};
use mimop::board_io::{UartLineConfig, UartParity};
use std::collections::VecDeque;
#[derive(Serialize, Deserialize)]
pub struct Uart {
    pub mode: u32,
    pub events: Events,
    pub pins: [u32; 4],
    pub config: u32,
    baud: u32,
    pub rate: Option<u32>,
    shorts: u32,
    errors: u32,
    rx: Dma,
    tx: Dma,
    receiving: bool,
    sending: bool,
    blocked: bool,
    stopping: bool,
    tx_due: Option<u64>,
    rx_due: Option<u64>,
    timeout: Option<u64>,
    holding: Option<u8>,
    fifo: VecDeque<u8>,
    pub wire: VecDeque<(u64, u8)>,
    pub output: Vec<u8>,
}
impl Default for Uart {
    fn default() -> Self {
        Self {
            mode: 0,
            events: Events::default(),
            pins: [!0; 4],
            config: 0,
            baud: 0x04000000,
            rate: None,
            shorts: 0,
            errors: 0,
            rx: Default::default(),
            tx: Default::default(),
            receiving: false,
            sending: false,
            blocked: false,
            stopping: false,
            tx_due: None,
            rx_due: None,
            timeout: None,
            holding: None,
            fifo: Default::default(),
            wire: Default::default(),
            output: vec![],
        }
    }
}
pub fn endpoint(o: u32, task: bool, mode: u32) -> bool {
    if task {
        matches!(o, 0 | 4 | 8 | 12) || o == 0x1c && mode != 8 || o == 0x2c && mode != 4
    } else {
        matches!(o, 0x100 | 0x104 | 0x108 | 0x11c | 0x124 | 0x144)
            || mode != 4 && matches!(o, 0x110 | 0x120 | 0x14c | 0x150 | 0x158)
    }
}
impl Uart {
    pub fn irq(&self) -> bool {
        self.mode != 0 && irq(self.events, |o| endpoint(o, false, self.mode))
    }
    pub fn valid(&self) -> bool {
        matches!(self.mode, 0 | 4 | 8)
            && self.fifo.len() <= 6
            && self.wire.len() <= 4096
            && self
                .wire
                .iter()
                .zip(self.wire.iter().skip(1))
                .all(|(a, b)| a.0 < b.0)
            && self.rx_due.is_none_or(|_| {
                self.mode == 8 && self.receiving && !self.fifo.is_empty() && self.rx.pending()
            })
            && self.tx_due.is_none_or(|_| {
                self.sending
                    && (if self.mode == 8 {
                        self.tx.pending()
                    } else {
                        self.holding.is_some()
                    })
            })
            && self.rx.valid()
            && self.tx.valid()
            && self.baud != 0
            && self.pins.iter().all(|p| *p < 48 || p >> 31 != 0)
    }
    pub fn line(&self) -> UartLineConfig {
        UartLineConfig {
            bit_ticks_num: 4 << 32,
            bit_ticks_den: self.baud.into(),
            data_bits: 8,
            parity: if self.config & 14 != 0 {
                UartParity::Even
            } else {
                UartParity::None
            },
            stop_bits: 1 + ((self.config >> 4) & 1) as u8,
        }
    }
    pub fn frame(&self, input: bool) -> u64 {
        let l = self.line();
        let bits = 9 + u64::from(l.stop_bits) + u64::from(l.parity != UartParity::None);
        if input && let Some(rate) = self.rate {
            return (bits * 64000000).div_ceil(u64::from(rate.max(1)));
        }
        (bits * l.bit_ticks_num).div_ceil(l.bit_ticks_den)
    }
    pub fn deadline(&self) -> Option<u64> {
        [
            self.tx_due,
            self.rx_due,
            self.timeout,
            self.wire.front().map(|v| v.0),
        ]
        .into_iter()
        .flatten()
        .min()
    }
    pub fn rts(&self) -> (u64, u64) {
        if self.mode == 0 || self.config & 1 == 0 || self.pins[0] >= 48 {
            return (0, 0);
        }
        let mask = 1 << self.pins[0];
        (
            mask,
            if self.receiving && (self.mode == 4 || self.rx.pending()) && self.fifo.len() < 4 {
                0
            } else {
                mask
            },
        )
    }
    fn emit(&mut self, c: &mut Context, o: u32) {
        signal(&mut self.events, c.out, c.base, o)
    }
    fn resume(&mut self, now: u64) {
        if self.sending
            && !self.blocked
            && self.tx_due.is_none()
            && (self.mode == 8 || self.holding.is_some())
        {
            self.tx_due = Some(now + self.frame(false))
        }
    }
    pub fn flow(&mut self, c: &mut Context) -> Option<()> {
        let blocked = self.mode != 0
            && self.config & 1 != 0
            && self.pins[2] < 48
            && c.pads & (1 << self.pins[2]) != 0;
        if blocked != self.blocked {
            self.blocked = blocked;
            self.emit(c, if blocked { 0x104 } else { 0x100 });
            if self.mode == 4 && self.shorts & (if blocked { 16 } else { 8 }) != 0 {
                self.task(c, if blocked { 4 } else { 0 })?
            }
        }
        self.resume(c.now);
        Some(())
    }
    fn start_rx(&mut self, c: &mut Context) -> Option<()> {
        if self.mode == 8 {
            self.rx.latch()?;
            self.emit(c, 0x14c);
            if self.rx.count == 0 {
                return None;
            }
            if !self.fifo.is_empty() {
                self.rx_due = Some(c.now + 1)
            }
        }
        self.timeout = None;
        self.receiving = true;
        Some(())
    }
    fn stop_rx(&mut self, c: &mut Context) {
        if self.receiving && self.mode == 8 && self.rx.pending() {
            self.emit(c, 0x110)
        }
        self.receiving = false;
        self.rx_due = None;
        self.timeout = Some(c.now + self.frame(false))
    }
    fn stop_tx(&mut self, c: &mut Context) {
        if self.mode == 8 {
            if self.sending {
                self.emit(c, 0x120)
            }
            self.emit(c, 0x158)
        }
        self.sending = false;
        self.stopping = false;
        self.tx_due = None
    }
    fn task(&mut self, c: &mut Context, o: u32) -> Option<()> {
        match o {
            0 => self.start_rx(c)?,
            4 => self.stop_rx(c),
            8 => {
                if self.mode == 8 {
                    if self.sending {
                        return None;
                    }
                    self.tx.latch()?;
                    self.emit(c, 0x150);
                    if self.tx.count == 0 {
                        self.emit(c, 0x120);
                        return Some(());
                    }
                }
                self.sending = true;
                self.resume(c.now)
            }
            12 => {
                if self.tx_due.is_some() {
                    self.stopping = true
                } else {
                    self.stop_tx(c)
                }
            }
            0x1c => {
                self.stop_rx(c);
                self.stop_tx(c)
            }
            0x2c if !self.receiving => {
                self.rx.latch()?;
                while self.rx.pending() && !self.fifo.is_empty() {
                    c.ram[self.rx.next()?] = self.fifo.pop_front()?
                }
                self.emit(c, 0x110)
            }
            _ => return None,
        }
        Some(())
    }
    pub fn accept(&self) -> bool {
        self.mode != 0 && self.pins[3] < 48 && self.receiving
    }
    pub fn arrival(&mut self, c: &mut Context, b: u8) {
        if self.fifo.len() == 6 {
            self.errors |= 1;
            self.emit(c, 0x124);
            return;
        }
        self.fifo.push_back(b);
        self.emit(c, 0x108);
        if self.mode == 8 && self.receiving && self.rx.pending() {
            self.rx_due.get_or_insert(c.now + 1);
        }
    }
    pub fn advance(&mut self, c: &mut Context) -> Option<()> {
        if self.tx_due == Some(c.now) {
            self.tx_due = None;
            let byte = if self.mode == 8 {
                c.ram[self.tx.next()?]
            } else {
                self.holding.take()?
            };
            if self.pins[1] < 48 {
                self.output.push(byte)
            }
            self.emit(c, 0x11c);
            if self.stopping {
                self.stop_tx(c)
            } else if self.mode == 8 && !self.tx.pending() {
                self.sending = false;
                self.emit(c, 0x120)
            } else {
                self.resume(c.now)
            }
        }
        if self.rx_due == Some(c.now) {
            self.rx_due = None;
            c.ram[self.rx.next()?] = self.fifo.pop_front()?;
            if !self.rx.pending() {
                self.emit(c, 0x110);
                if self.shorts & 32 != 0 {
                    self.start_rx(c)?
                }
                if self.shorts & 64 != 0 {
                    self.stop_rx(c)
                }
            } else if !self.fifo.is_empty() {
                self.rx_due = Some(c.now + 1)
            }
        }
        if self.timeout == Some(c.now) {
            self.timeout = None;
            self.emit(c, 0x144)
        }
        if self.wire.front().is_some_and(|v| v.0 == c.now) {
            let (_, b) = self.wire.pop_front()?;
            if self.accept() {
                self.arrival(c, b)
            }
        }
        Some(())
    }
    pub fn access(&mut self, c: &mut Context, o: u32, w: Option<u32>) -> Option<u32> {
        let v = w.unwrap_or(0);
        if endpoint(o, false, self.mode) {
            return self.events.access(o, Some((o - 256) / 4), w);
        }
        if self.mode != 0 && endpoint(o, true, self.mode) {
            if v == 1 {
                self.task(c, o)?
            }
            return Some(0);
        }
        match o {
            0x500 => {
                if let Some(m) = w {
                    if m == 0 {
                        self.sending = false;
                        self.receiving = false;
                        self.timeout = None;
                        self.tx_due = None;
                        self.rx_due = None;
                        self.stopping = false;
                        self.fifo.clear();
                        self.holding = None;
                        self.blocked = false
                    } else if m != 8 && (m != 4 || c.base != 0x40002000)
                        || self.mode != 0 && self.mode != m
                    {
                        return None;
                    }
                    self.mode = m
                }
                Some(self.mode)
            }
            0x508..=0x514 => psel(
                &mut self.pins[((o - 0x508) / 4) as usize],
                w,
                self.mode != 0,
            ),
            0x524 if w != Some(0) => reg(&mut self.baud, w),
            0x56c if v & !31 == 0 && matches!(v & 14, 0 | 14) => reg(&mut self.config, w),
            0x200
                if v == 0
                    || self.mode != 8 && c.base == 0x40002000 && matches!(v, 8 | 16 | 24)
                    || self.mode != 4 && matches!(v, 32 | 64) =>
            {
                reg(&mut self.shorts, w)
            }
            0x300 if self.mode != 4 => reg(&mut self.events.enabled, w),
            0x304 | 0x308 => self.events.access(o, None, w),
            0x480 => {
                self.errors &= !v;
                Some(self.errors)
            }
            0x518 if self.mode == 4 && w.is_none() => {
                Some(self.fifo.pop_front().unwrap_or(0).into())
            }
            0x51c if self.mode == 4 && self.holding.is_none() => {
                self.holding = Some(w? as u8);
                self.resume(c.now);
                Some(0)
            }
            0x534..=0x53c if self.mode != 4 => self.rx.access(o - 0x534, w),
            0x544..=0x54c if self.mode != 4 => self.tx.access(o - 0x544, w),
            _ => None,
        }
    }
}
