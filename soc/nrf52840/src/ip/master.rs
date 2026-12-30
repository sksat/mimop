use super::{serial::*, *};
use mimop::components::{i2c_target::*, spi_target::*};

#[derive(Serialize, Deserialize)]
pub struct Master {
    pub spi: SpiPort,
    pub i2c: I2cPort,
    pub mode: u32,
    pub events: Events,
    pub due: Option<u64>,
    pub pins: [u32; 3],
    freq: u32,
    shorts: u32,
    config: u32,
    orc: u32,
    address: u32,
    errors: u32,
    tx: Dma,
    rx: Dma,
    txd: Option<u8>,
    rxd: u8,
    reading: bool,
    addressing: bool,
    stopping: bool,
    suspended: bool,
    active: bool,
}
impl Default for Master {
    fn default() -> Self {
        Self {
            spi: Default::default(),
            i2c: Default::default(),
            mode: 0,
            events: Default::default(),
            due: None,
            pins: [!0; 3],
            freq: 0x04000000,
            shorts: 0,
            config: 0,
            orc: 0,
            address: 0,
            errors: 0,
            tx: Default::default(),
            rx: Default::default(),
            txd: None,
            rxd: 0,
            reading: false,
            addressing: false,
            stopping: false,
            suspended: false,
            active: false,
        }
    }
}
pub fn endpoint(m: u32, o: u32, task: bool) -> bool {
    match (m, task) {
        (7, true) => matches!(o, 16 | 20 | 28 | 32),
        (5 | 6, true) => matches!(o, 0 | 8 | 20 | 28 | 32),
        (7, false) => matches!(o, 0x104 | 0x110 | 0x118 | 0x120 | 0x14c),
        (1, false) => o == 0x108,
        (5, false) => matches!(o, 0x104 | 0x108 | 0x11c | 0x124 | 0x138 | 0x148),
        (6, false) => matches!(o, 0x104 | 0x124 | 0x148 | 0x14c | 0x150 | 0x15c | 0x160),
        _ => false,
    }
}
pub fn modes(i: usize) -> &'static [u32] {
    match i {
        0 | 1 => &[1, 5, 6, 7],
        2 => &[1, 7],
        _ => &[7],
    }
}
impl Master {
    pub fn irq(&self) -> bool {
        self.mode != 0 && irq(self.events, |o| endpoint(self.mode, o, false))
    }
    pub fn valid(&self) -> bool {
        self.tx.valid() && self.rx.valid() && self.pins.iter().all(|p| *p < 48 || p >> 31 != 0)
    }
    pub fn links(&mut self) {
        let [a, b, c] = self.pins;
        self.spi.refresh_links(|r| SpiLinks {
            sck: matches!(self.mode, 1 | 7) && a == r.sck as u32,
            mosi: r.mosi.map(u32::from) == Some(b),
            miso: r.miso.map(u32::from) == Some(c),
        });
        self.i2c.refresh_links(|r| {
            matches!(self.mode, 5 | 6) && a == r.scl as u32 && b == r.sda as u32
        });
    }
    pub fn pads(&mut self, pads: u64) {
        for i in 0..self.spi.components().len() {
            if let Some(cs) = self.spi.components()[i].cs {
                self.spi.set_cs_level(cs, pads & (1 << cs) != 0)
            }
            if let Some(SpiComponent::St7789(d)) = self.spi.component_mut(i) {
                d.pads(pads)
            }
        }
    }
    fn period(&self) -> Option<u64> {
        if matches!(self.mode, 5 | 6) {
            return match self.freq {
                0x01980000 => Some(5760),
                0x04000000 => Some(2304),
                0x06400000 | 0x06680000 => Some(1440),
                _ => None,
            };
        }
        match self.freq {
            0x0a000000 => Some(32),
            0x14000000 => Some(16),
            f if f.is_power_of_two() && f >= 0x02000000 => Some((1u64 << 37) / u64::from(f)),
            _ => None,
        }
    }
    fn pending(&self) -> bool {
        if self.reading {
            self.rx.pending()
        } else {
            self.tx.pending()
        }
    }
    fn schedule(&mut self, c: &Context) -> Option<()> {
        self.due = Some(c.now + self.period()?);
        Some(())
    }
    fn emit(&mut self, c: &mut Context, o: u32) {
        signal(&mut self.events, c.out, c.base, o)
    }
    fn start(&mut self, c: &mut Context, read: bool) -> Option<()> {
        self.suspended = false;
        self.active = true;
        self.reading = read;
        if self.mode == 7 {
            self.rx.latch()?;
            self.tx.latch()?;
            self.emit(c, 0x14c);
            if !self.rx.pending() && !self.tx.pending() {
                return None;
            }
        } else {
            self.addressing = true;
            if self.mode == 6 {
                if read {
                    self.rx.latch()?;
                    self.emit(c, 0x14c)
                } else {
                    self.tx.latch()?;
                    self.emit(c, 0x150)
                }
            }
            self.i2c.start();
        }
        self.schedule(c)
    }
    fn stop(&mut self, c: &mut Context) {
        if matches!(self.mode, 5 | 6) {
            self.i2c.stop()
        }
        self.due = None;
        self.active = false;
        self.suspended = false;
        self.addressing = false;
        self.stopping = false;
        self.emit(c, 0x104)
    }
    fn suspend(&mut self, c: &mut Context) {
        self.suspended = true;
        self.due = None;
        if self.mode != 7 {
            self.emit(c, 0x148)
        }
    }
    fn shift(&mut self, c: &mut Context) -> Option<()> {
        let byte = if self.mode == 1 {
            self.txd.take()?
        } else if self.tx.pending() {
            let b = c.ram[self.tx.next()?];
            if !self.tx.pending() {
                self.emit(c, 0x120)
            }
            b
        } else {
            self.orc as u8
        };
        let order = |b: u8| {
            if self.config & 1 != 0 {
                b.reverse_bits()
            } else {
                b
            }
        };
        self.rxd = order(self.spi.exchange(order(byte).into(), 8) as u8);
        if self.mode == 1 {
            self.emit(c, 0x108);
            return Some(());
        }
        if self.rx.pending() {
            c.ram[self.rx.next()?] = self.rxd;
            if !self.rx.pending() {
                self.emit(c, 0x110)
            }
        }
        if self.tx.pending() || self.rx.pending() {
            self.schedule(c)?
        } else {
            self.active = false;
            self.emit(c, 0x118);
            if self.shorts & 0x20000 != 0 {
                self.start(c, false)?
            }
        }
        Some(())
    }
    fn nack(&mut self, c: &mut Context, error: u32) {
        self.errors |= error;
        self.emit(c, 0x124)
    }
    pub fn advance(&mut self, c: &mut Context) -> Option<()> {
        self.due = None;
        if matches!(self.mode, 1 | 7) {
            return self.shift(c);
        }
        let read = self.reading;
        if self.addressing {
            self.addressing = false;
            if !self.i2c.address(self.address as u8, read) {
                self.nack(c, 2);
                if self.stopping {
                    self.stop(c)
                }
                return Some(());
            }
            if self.stopping {
                self.stop(c);
                return Some(());
            }
            if self.mode == 5 && !read && self.txd.is_none() {
                return Some(());
            }
            if self.mode == 5 || self.pending() {
                return self.schedule(c);
            }
        } else if read {
            self.rxd = self.i2c.read();
            if self.mode == 6 {
                c.ram[self.rx.next()?] = self.rxd
            }
            self.i2c.master_ack(if self.mode == 5 {
                self.shorts & 2 == 0
            } else {
                self.rx.pending()
            });
        } else {
            let b = if self.mode == 5 {
                self.txd.take()?
            } else {
                c.ram[self.tx.next()?]
            };
            if !self.i2c.write(b) {
                self.nack(c, 4);
                return Some(());
            }
        }
        if self.mode == 5 {
            self.emit(c, if read { 0x108 } else { 0x11c });
            self.emit(c, 0x138);
            if self.shorts & 2 != 0 {
                self.stop(c)
            } else if self.shorts & 1 != 0 {
                self.suspend(c)
            } else if read {
                self.schedule(c)?
            }
        } else if self.pending() {
            self.schedule(c)?
        } else {
            self.emit(c, if read { 0x15c } else { 0x160 });
            match (self.shorts >> if read { 10 } else { 7 }) & 7 {
                0 => (),
                1 => self.start(c, !read)?,
                2 => self.suspend(c),
                4 => self.stop(c),
                _ => return None,
            }
        }
        Some(())
    }
    pub fn access(&mut self, i: usize, c: &mut Context, o: u32, w: Option<u32>) -> Option<u32> {
        let v = w.unwrap_or(0);
        let m = self.mode;
        if endpoint(m, o, true) {
            if v == 1 {
                match o {
                    0 | 8 | 16 => self.start(c, o == 0)?,
                    // The address byte on the wire is finished first, so that an empty
                    // transfer still finds out whether a device answers.
                    20 if self.addressing && self.due.is_some() => self.stopping = true,
                    20 => self.stop(c),
                    28 => self.suspend(c),
                    32 => {
                        if self.suspended {
                            self.suspended = false;
                            if self.active
                                && (self.addressing
                                    || match m {
                                        5 => self.reading || self.txd.is_some(),
                                        6 => self.pending(),
                                        _ => true,
                                    })
                            {
                                self.schedule(c)?
                            }
                        }
                    }
                    _ => return None,
                }
            }
            return Some(0);
        }
        if endpoint(m, o, false) || m == 0 && modes(i).iter().any(|&mode| endpoint(mode, o, false))
        {
            return self.events.access(o, Some((o - 256) / 4), w);
        }
        match o {
            0x500 => {
                if let Some(mode) = w {
                    if mode == 0 {
                        if matches!(m, 5 | 6) {
                            self.i2c.stop()
                        }
                        self.active = false;
                        self.due = None;
                        self.txd = None;
                        self.suspended = false;
                        self.stopping = false;
                        self.addressing = false
                    } else if !modes(i).contains(&mode) || m != 0 && mode != m {
                        return None;
                    }
                    self.mode = mode;
                    self.links()
                }
                Some(self.mode)
            }
            0x508..=0x510 if o != 0x510 || !matches!(m, 5 | 6) => {
                psel(&mut self.pins[((o - 0x508) / 4) as usize], w, m != 0)
            }
            0x524 if !matches!(v, 0x0a000000 | 0x14000000) || i == 3 => reg(&mut self.freq, w),
            0x534..=0x540 if matches!(m, 0 | 6 | 7) => self.rx.access(o - 0x534, w),
            0x544..=0x550 if matches!(m, 0 | 6 | 7) => self.tx.access(o - 0x544, w),
            0x554 if matches!(m, 0 | 1 | 7) && v < 8 => reg(&mut self.config, w),
            0x5c0 if matches!(m, 0 | 7) && v < 256 => reg(&mut self.orc, w),
            0x588 if i < 2 && matches!(m, 0 | 5 | 6) && v < 128 => reg(&mut self.address, w),
            0x4c4 if i < 2 && matches!(m, 0 | 5 | 6) => {
                self.errors &= !v;
                Some(self.errors)
            }
            0x518 if matches!(m, 1 | 5) && w.is_none() => Some(self.rxd.into()),
            0x51c if matches!(m, 1 | 5) && self.txd.is_none() => {
                self.txd = Some(w? as u8);
                if m == 1 || self.active && !self.addressing && !self.suspended {
                    self.schedule(c)?
                }
                Some(0)
            }
            0x200
                if v & !match m {
                    5 => 3,
                    6 => 0x1f80,
                    7 => 0x20000,
                    0 => 0x21f83,
                    _ => return None,
                } == 0 =>
            {
                reg(&mut self.shorts, w)
            }
            0x300 if i < 2 && matches!(m, 0 | 6) => reg(&mut self.events.enabled, w),
            0x304 | 0x308 => self.events.access(o, None, w),
            _ => None,
        }
    }
}
