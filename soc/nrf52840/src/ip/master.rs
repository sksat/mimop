mod control;
mod target;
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
    pub csn: u32,
    control: control::Control,
    target: target::Target,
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
    wired_target: bool,
    remaining: Option<u64>,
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
            csn: !0,
            control: Default::default(),
            target: target::Target {
                sem: 1,
                ..Default::default()
            },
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
            wired_target: false,
            remaining: None,
            suspended: false,
            active: false,
        }
    }
}
pub fn endpoint(m: u32, o: u32, task: bool) -> bool {
    match (m, task) {
        (2, true) => matches!(o, 0x24 | 0x28),
        (2, false) => matches!(o, 0x104 | 0x110 | 0x128),
        (9, true) => matches!(o, 0x14 | 0x1c | 0x20 | 0x30 | 0x34),
        (9, false) => matches!(o, 0x104 | 0x124 | 0x14c | 0x150 | 0x164 | 0x168),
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
        0 | 1 => &[1, 2, 5, 6, 7, 9],
        2 => &[1, 2, 7],
        _ => &[7],
    }
}
pub struct Peer<'a> {
    pub port: &'a mut Master,
    pub base: u32,
    pub links: (bool, bool),
}
impl Peer<'_> {
    fn apply<R>(&mut self, c: &mut Context, f: impl FnOnce(&mut Master, &mut Context) -> R) -> R {
        let base = c.base;
        c.base = self.base;
        let r = f(self.port, c);
        c.base = base;
        r
    }
}
impl Master {
    pub fn stretch(&mut self, now: u64, hold: bool) {
        if hold {
            if let Some(due) = self.due.take() {
                self.remaining = Some(due - now);
            }
        } else if let Some(delay) = self.remaining.take()
            && self.active
            && !self.suspended
        {
            self.due = Some(now + delay)
        }
    }
    pub fn irq(&self) -> bool {
        self.mode != 0 && irq(self.events, |o| endpoint(self.mode, o, false))
    }
    pub fn valid(&self) -> bool {
        self.remaining
            .is_none_or(|d| d > 0 && self.mode == 6 && self.active && self.due.is_none())
            && self.control.valid()
            && self.target.sem <= 3
            && (self.csn < 48 || self.csn >> 31 != 0)
            && self.tx.valid()
            && self.rx.valid()
            && self.pins.iter().all(|p| *p < 48 || p >> 31 != 0)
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
        let stretch = if self.mode == 6 && !self.addressing && !self.wired_target {
            self.i2c.stretch_cycles() as u64
        } else {
            0
        };
        self.remaining = None;
        self.due = Some(c.now + self.period()? + stretch);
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
            return self.clock_spi(c);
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
        self.release_csn(c.now);
        if matches!(self.mode, 5 | 6) {
            self.i2c.stop()
        }
        self.due = None;
        self.remaining = None;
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
    fn shift(&mut self, c: &mut Context, peer: Option<Peer>) -> Option<()> {
        let byte = if self.mode == 1 {
            self.txd.take()?
        } else if self.tx.pending() {
            let b = *c.byte(self.tx.next()?);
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
        self.rxd = if let Some(mut p) = peer {
            if (p.port.config ^ self.config) & 6 != 0
                || self
                    .spi
                    .components()
                    .iter()
                    .any(|a| a.selected && a.links.sck)
            {
                return None;
            }
            let reverse = (p.port.config ^ self.config) & 1 != 0;
            let encode = |v: u8| if reverse { v.reverse_bits() } else { v };
            let (mosi, miso) = p.links;
            let b = p.apply(c, |t, c| {
                t.exchange(c, if mosi { encode(byte) } else { 255 })
            });
            if miso { encode(b) } else { 255 }
        } else {
            order(self.spi.exchange(order(byte).into(), 8) as u8)
        };
        if self.mode == 1 {
            self.emit(c, 0x108);
            return Some(());
        }
        if self.rx.pending() {
            *c.byte(self.rx.next()?) = self.rxd;
            if !self.rx.pending() {
                self.emit(c, 0x110)
            }
        }
        if self.tx.pending() || self.rx.pending() {
            self.schedule(c)?
        } else {
            self.finish_spi(c)?
        }
        Some(())
    }
    fn nack(&mut self, c: &mut Context, error: u32) {
        self.errors |= error;
        self.emit(c, 0x124)
    }
    pub fn advance(&mut self, c: &mut Context, mut peer: Option<Peer>) -> Option<()> {
        self.due = None;
        if matches!(self.mode, 1 | 7) {
            return self.advance_spi(c, peer);
        }
        let read = self.reading;
        if self.addressing {
            self.addressing = false;
            let component = self.i2c.address(self.address as u8, read);
            let wired = peer
                .as_mut()
                .is_some_and(|p| p.apply(c, |t, c| t.command(c, self.address as u8, read)));
            if component && wired {
                return None;
            }
            self.wired_target = wired;
            if !component && !wired {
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
            self.rxd = if self.wired_target {
                peer?.apply(c, |t, c| t.transmit(c))
            } else {
                self.i2c.read()
            };
            if self.mode == 6 {
                *c.byte(self.rx.next()?) = self.rxd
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
                *c.byte(self.tx.next()?)
            };
            let ack = if self.wired_target {
                peer?.apply(c, |t, c| t.receive(c, b))
            } else {
                self.i2c.write(b)
            };
            if !ack {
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
                if matches!(m, 2 | 9) {
                    self.target_task(c, o)?;
                    return Some(0);
                }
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
                        self.disable_target();
                        self.release_csn(c.now);
                        if matches!(m, 5 | 6) {
                            self.i2c.stop()
                        }
                        self.remaining = None;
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
            0x400 if i < 3 && matches!(m, 0 | 2) && w.is_none() => Some(self.target.sem),
            0x440 if i < 3 && matches!(m, 0 | 2) => {
                self.target.status &= !v;
                Some(self.target.status)
            }
            0x514 | 0x560..=0x570 if i == 3 => self.control_access(o, w),
            0x514 if matches!(m, 0 | 2) => psel(&mut self.csn, w, m != 0),
            0x55c if i < 3 && matches!(m, 0 | 2) && v < 256 => reg(&mut self.target.def, w),
            0x4d0 if i < 2 && matches!(m, 0 | 9) => {
                self.target.errors &= !v;
                Some(self.target.errors)
            }
            0x4d4 if i < 2 && matches!(m, 0 | 9) && w.is_none() => Some(self.target.matched),
            0x58c if i < 2 && matches!(m, 0 | 9) && v < 128 => reg(&mut self.target.second, w),
            0x594 if i < 2 && matches!(m, 0 | 9) && v < 4 => reg(&mut self.target.enabled, w),
            0x508..=0x510 if o != 0x510 || !matches!(m, 5 | 6 | 9) => {
                psel(&mut self.pins[((o - 0x508) / 4) as usize], w, m != 0)
            }
            0x524 if !matches!(m, 2 | 9) && (!matches!(v, 0x0a000000 | 0x14000000) || i == 3) => {
                reg(&mut self.freq, w)
            }
            0x534..=0x540 if matches!(m, 0 | 2 | 6 | 7 | 9) => self.rx.access(o - 0x534, w),
            0x544..=0x550 if matches!(m, 0 | 2 | 6 | 7 | 9) => self.tx.access(o - 0x544, w),
            0x554 if matches!(m, 0 | 1 | 2 | 7) && v < 8 => reg(&mut self.config, w),
            0x5c0 if matches!(m, 0 | 2 | 7 | 9) && v < 256 => reg(&mut self.orc, w),
            0x588 if i < 2 && matches!(m, 0 | 5 | 6 | 9) && v < 128 => reg(&mut self.address, w),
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
                    2 => 4,
                    9 => 0x6000,
                    5 => 3,
                    6 => 0x1f80,
                    7 => 0x20000,
                    0 => 0x27f87,
                    _ => return None,
                } == 0 =>
            {
                reg(&mut self.shorts, w)
            }
            0x300 if i < 2 && matches!(m, 0 | 6 | 9) => reg(&mut self.events.enabled, w),
            0x304 | 0x308 => self.events.access(o, None, w),
            _ => None,
        }
    }
}
