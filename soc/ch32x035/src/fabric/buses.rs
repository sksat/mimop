//! Frame and byte boundaries in HCLK cycles (RM chapters 15 and 16).
use super::*;
use mimop::components::{
    i2c_bus::{Event, I2cBus, Reply},
    spi_target::SpiPort,
};

pub(super) const SPI: u32 = 1 << 12;
pub(super) const I2C: u32 = 1 << 21;
pub(super) const SPI_DR: u32 = 0x4001300c;
pub(super) const I2C_DR: u32 = 0x40005410;

#[derive(Default, Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Buses {
    pub spi: SpiPort,
    pub i2c: I2cBus,
    pub frames: u64,
    ctl: u32,
    interrupts: u32,
    rx: Option<u16>,
    overrun: bool,
    clear: bool,
    pending: Option<(u64, u16)>,
    cr: u32,
    cr2: u32,
    clock: u32,
    sr: u32,
    status: u32,
    seen: bool,
    data: u8,
    event: Option<(u64, Event)>,
}

impl PartialEq for Buses {
    fn eq(&self, other: &Self) -> bool {
        mimop::state::variant_bytes(self).ok() == mimop::state::variant_bytes(other).ok()
    }
}
impl Eq for Buses {}

impl Buses {
    pub(super) fn due(&self) -> u64 {
        self.pending
            .map_or(u64::MAX, |x| x.0)
            .min(self.event.map_or(u64::MAX, |x| x.0))
    }
    pub(super) fn reset_spi(&mut self) {
        self.pending = None;
        self.ctl = 0;
        self.interrupts = 0;
        self.rx = None;
        self.overrun = false;
        self.clear = false;
    }
    pub(super) fn reset_i2c(&mut self) {
        if self.status != 0 {
            self.i2c.exchange(Event::Stop);
        }
        self.cr = 0;
        self.cr2 = 0;
        self.clock = 0;
        self.sr = 0;
        self.status = 0;
        self.event = None;
        self.seen = false;
    }
    fn stat(&self) -> u32 {
        u32::from(self.rx.is_some())
            | if self.pending.is_some() { 128 } else { 2 }
            | u32::from(self.overrun) << 6
    }
    fn bits(&self) -> u8 {
        if self.ctl & 2048 == 0 { 8 } else { 16 }
    }
    fn order(&self, v: u16) -> u16 {
        if self.ctl & 128 != 0 {
            v.reverse_bits() >> (16 - self.bits())
        } else {
            v
        }
    }
    pub(super) fn spi_access(&mut self, now: u64, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or_default();
        match a {
            36 if v == 0 => Ok(0),
            0 if v & !0xcbff == 0 && matches!(v & 0xc000, 0 | 0xc000) => {
                if w.is_some() {
                    if v & 64 != 0 && v & 0x304 != 0x304 {
                        return Err("SPI1 requires master software NSS".into());
                    }
                    if self.pending.is_some() && v != self.ctl {
                        return Err("SPI1 reconfigured during transfer".into());
                    }
                    self.ctl = v;
                }
                Ok(self.ctl)
            }
            4 if v & !0xe3 == 0 => {
                if w.is_some() {
                    self.interrupts = v
                }
                Ok(self.interrupts)
            }
            8 if w == Some(0) => Ok(0),
            8 if w.is_none() => {
                let s = self.stat();
                if self.clear {
                    self.clear = false;
                    self.overrun = false;
                }
                Ok(s)
            }
            12 if w.is_none() => {
                self.clear = self.overrun;
                Ok(self.rx.take().unwrap_or(0) as u32)
            }
            12 if self.ctl & 64 != 0 && self.pending.is_none() && v < 1 << self.bits() => {
                let cycles = (self.bits() as u64 * 2) << ((self.ctl >> 3) & 7);
                self.pending = Some((now + cycles, self.order(v as u16)));
                Ok(0)
            }
            _ => Err(format!("unsupported SPI1 +{a:#x} {w:x?}")),
        }
    }
    fn queue(&mut self, now: u64, event: Event) -> Result<(), String> {
        if self.event.is_some() || self.clock & 4095 == 0 {
            return Err(format!("I2C1 busy or missing CKCFGR: {event:?}"));
        }
        let clocks = if matches!(event, Event::Address(..) | Event::Write(_) | Event::Read) {
            9
        } else {
            1
        };
        let period = (self.clock & 4095)
            * match self.clock >> 14 {
                0 => 2,
                2 => 3,
                _ => 25,
            };
        self.event = Some((now + u64::from(clocks * period), event));
        Ok(())
    }
    pub(super) fn i2c_access(&mut self, now: u64, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or_default();
        match a {
            0 if v == 0x8000 => {
                self.reset_i2c();
                self.cr = v;
                Ok(v)
            }
            0 if v & !0xf01 == 0 => {
                if w.is_some() {
                    self.cr = v;
                    if v & 0x100 != 0 {
                        self.queue(
                            now,
                            if self.status == 0 {
                                Event::Start
                            } else {
                                Event::Restart
                            },
                        )?;
                    } else if v & 0x200 != 0 && self.event.is_none() {
                        self.queue(now, Event::Stop)?;
                    }
                }
                Ok(self.cr)
            }
            4 if v & !0x1f3f == 0 => {
                if w.is_some() {
                    self.cr2 = v
                }
                Ok(self.cr2)
            }
            28 if v & !0xcfff == 0 => {
                if w.is_some() {
                    self.clock = v
                }
                Ok(self.clock)
            }
            20 => {
                if w.is_some() {
                    self.sr &= v | 255;
                } else {
                    self.seen = self.sr & 2 != 0;
                }
                Ok(self.sr)
            }
            24 if w.is_none() => {
                if self.seen {
                    self.seen = false;
                    self.sr &= !2;
                    if self.status & 4 != 0 {
                        self.sr |= 128;
                    } else {
                        self.queue(now, Event::Read)?;
                    }
                }
                Ok(self.status)
            }
            16 if w.is_some() && v <= 255 && self.sr & 0x81 != 0 => {
                let e = if self.sr & 1 != 0 {
                    Event::Address((v >> 1) as u8, v & 1 != 0)
                } else {
                    Event::Write(v as u8)
                };
                self.queue(now, e)?;
                self.sr = 0;
                Ok(0)
            }
            16 if w.is_none() && self.sr & 64 != 0 => {
                self.sr &= !64;
                if self.cr & 0x600 == 0x400 && self.status != 0 {
                    self.queue(now, Event::Read)?;
                }
                Ok(self.data.into())
            }
            _ => Err(format!("unsupported I2C1 +{a:#x} {w:x?}")),
        }
    }
    pub(super) fn request(&self, addr: u32, tx: bool) -> bool {
        if addr == SPI_DR {
            self.ctl & 64 != 0
                && self.interrupts & (1 << u32::from(tx)) != 0
                && self.stat() & if tx { 2 } else { 1 } != 0
        } else {
            self.cr2 & 2048 != 0 && self.sr & if tx { 128 } else { 64 } != 0
        }
    }
    pub(crate) fn events(&mut self, now: u64) {
        if let Some((due, word)) = self.pending
            && due <= now
        {
            self.pending = None;
            let r = self.spi.exchange(word, self.bits());
            self.frames += 1;
            if self.ctl & 0xc000 == 0 && self.rx.is_some() {
                self.overrun = true
            } else if self.ctl & 0xc000 == 0 {
                self.rx = Some(self.order(r));
            }
        }
        if let Some((due, e)) = self.event
            && due <= now
        {
            self.event = None;
            let reply = self.i2c.exchange(e);
            if reply == Reply::Nack {
                self.sr = 1 << 10;
                return;
            }
            match e {
                Event::Start | Event::Restart => {
                    self.cr &= !256;
                    self.status = 3;
                    self.sr = 1;
                }
                Event::Address(_, read) => {
                    self.status = if read { 3 } else { 7 };
                    self.sr = 2;
                }
                Event::Write(_) => self.sr = 132,
                Event::Read => {
                    if let Reply::Byte(b) = reply {
                        self.data = b;
                        self.sr = 64;
                        self.i2c.exchange(Event::Ack(self.cr & 1024 != 0));
                    }
                }
                Event::Stop => {
                    self.cr &= !512;
                    self.status = 0;
                    self.sr &= 64;
                }
                Event::Ack(_) => unreachable!(),
            }
            if self.cr & 512 != 0 {
                self.i2c.exchange(Event::Stop);
                self.cr &= !512;
                self.status = 0;
                self.sr &= 64;
            }
        }
    }
}
impl Fabric {
    pub(super) fn bus_access(&mut self, a: u32, n: usize, w: Option<u32>) -> Result<u32, String> {
        if !matches!(n, 2 | 4) && !(n == 1 && matches!(a, SPI_DR | I2C_DR)) {
            return Err(format!("unsupported serial bus width {n} at {a:#x}"));
        }
        match a {
            0x40013000..=0x400133ff if self.apb2 & !self.rst2 & SPI != 0 => {
                self.buses.spi_access(self.cycles, a & 1023, w)
            }
            0x40005400..=0x400057ff if self.apb1 & !self.rst1 & I2C != 0 => {
                self.buses.i2c_access(self.cycles, a & 1023, w)
            }
            _ => Err(format!("SPI1/I2C1 clock or reset at {a:#x}")),
        }
    }
    pub(super) fn bus_lines(&self, p: &mut Pfic) {
        let b = &self.buses;
        let s = b.stat();
        p.line(
            33,
            self.apb2 & SPI != 0
                && (s & 1 != 0 && b.interrupts & 64 != 0
                    || s & 2 != 0 && b.interrupts & 128 != 0
                    || b.overrun && b.interrupts & 32 != 0),
        );
        p.line(
            30,
            self.apb1 & I2C != 0
                && b.cr2 & 512 != 0
                && (b.sr & 7 != 0 || b.cr2 & 1024 != 0 && b.sr & 192 != 0),
        );
        p.line(
            31,
            self.apb1 & I2C != 0 && b.cr2 & 256 != 0 && b.sr & 0xff00 != 0,
        );
    }
}
