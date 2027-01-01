//! Frame and byte boundaries in HCLK cycles (RM chapters 15 and 16).
use super::*;
mod slave;
use mimop::board_io::{InputError, SpiResult, SpiTransfer};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Burst {
    transfer: SpiTransfer,
    start: u64,
    frame_ticks: u64,
    words: Vec<Option<u16>>,
}
impl Burst {
    fn due(&self) -> u64 {
        self.start.saturating_add(
            self.frame_ticks
                .saturating_mul(self.words.len() as u64 + 1)
                .div_ceil(self.transfer.hz as u64),
        )
    }
}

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
    burst: Option<Box<Burst>>,
    pub(crate) replies: std::collections::VecDeque<SpiResult>,
    crc: SpiCrc,
    fault: bool,
    clear_fault: bool,
    tx: Option<u16>,
    ctl: u32,
    interrupts: u32,
    rx: Option<u16>,
    overrun: bool,
    clear: bool,
    pub(super) pending: Option<(u64, u16)>,
    slave: slave::Slave,
    address_low: bool,
    arbitration_lost: bool,
    peer_clock: Option<(u32, u32)>,
    alert: bool,
    cr: u32,
    cr2: u32,
    clock: u32,
    sr: u32,
    status: u32,
    seen: bool,
    data: u8,
    shift: Option<u8>,
    pub(super) event: Option<(u64, Event)>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct SpiCrc {
    polynomial: u16,
    tx: u16,
    rx: u16,
    sending: bool,
    error: bool,
}
impl Default for SpiCrc {
    fn default() -> Self {
        Self {
            polynomial: 7,
            tx: 0,
            rx: 0,
            sending: false,
            error: false,
        }
    }
}

impl Buses {
    fn receive_frame(&mut self, tx: Option<u16>, rx: u16) -> Result<(), String> {
        if self.crc.sending {
            self.crc.error |= self.order(rx) != self.crc.rx;
            self.crc.sending = false;
            return Ok(());
        }
        if self.ctl & 0x2000 != 0 {
            let bits = self.bits();
            let top = 1 << (bits - 1);
            let poly = self.crc.polynomial;
            let advance = |mut state: u16, word: u16| {
                state ^= word;
                for _ in 0..bits {
                    state = (state << 1) ^ if state & top != 0 { poly } else { 0 };
                }
                state & (u16::MAX >> (16 - bits))
            };
            self.crc.tx = advance(
                self.crc.tx,
                tx.ok_or("SPI1 CRC without slave transmit data")?,
            );
            self.crc.rx = advance(self.crc.rx, rx);
            if self.ctl & 0x1000 != 0 {
                self.ctl &= !0x1000;
                self.crc.sending = true;
            }
        }
        if self.rx.is_some() {
            self.overrun = true;
        } else {
            self.rx = Some(self.order(rx));
        }
        Ok(())
    }
}

impl PartialEq for Buses {
    fn eq(&self, other: &Self) -> bool {
        mimop::state::variant_bytes(self).ok() == mimop::state::variant_bytes(other).ok()
    }
}
impl Eq for Buses {}

impl Buses {
    pub(super) fn due(&self, spi: bool, i2c: bool) -> u64 {
        self.pending
            .filter(|_| spi)
            .map_or(u64::MAX, |x| x.0)
            .min(self.burst.as_ref().map_or(u64::MAX, |b| b.due()))
            .min(self.i2c.next_event().unwrap_or(u64::MAX))
            .min(self.event.filter(|_| i2c).map_or(u64::MAX, |x| x.0))
    }
    pub(super) fn reset_spi(&mut self) {
        self.pending = None;
        self.crc = Default::default();
        self.ctl = 0;
        self.tx = None;
        self.fault = false;
        self.clear_fault = false;
        self.interrupts = 0;
        self.rx = None;
        self.overrun = false;
        self.clear = false;
    }
    pub(super) fn reset_i2c(&mut self) {
        if self.status != 0 {
            self.i2c.exchange(Event::Stop);
        }
        self.i2c.release();
        self.arbitration_lost = false;
        self.address_low = false;
        self.slave = Default::default();
        self.cr = 0;
        self.cr2 = 0;
        self.clock = 0;
        self.sr = 0;
        self.status = 0;
        self.event = None;
        self.shift = None;
        self.seen = false;
    }
    fn stat(&self) -> u32 {
        u32::from(self.rx.is_some())
            | u32::from(self.pending.is_none() && self.tx.is_none()) << 1
            | u32::from(self.pending.is_some() || self.burst.is_some()) << 7
            | u32::from(self.crc.error) << 4
            | u32::from(self.fault) << 5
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
            16 if w.is_none() || v <= 65535 && self.ctl & 64 == 0 => {
                if w.is_some() {
                    self.crc.polynomial = v as u16;
                }
                Ok(self.crc.polynomial.into())
            }
            20 if w.is_none() => Ok(self.crc.rx.into()),
            24 if w.is_none() => Ok(self.crc.tx.into()),
            0 if v <= 65535
                && v & 0xc000 != 0x4000
                && !(v & 4 != 0 && (v & 0xc000 == 0x8000 || v & 1024 != 0)) =>
            {
                if w.is_some() {
                    if v & 0x2000 != 0 && v & 0xc400 != 0
                        || v & 0x3000 == 0x1000
                        || self.ctl & 64 != 0 && (v ^ self.ctl) & 0x2000 != 0
                    {
                        return Err("SPI1 invalid CRC mode change".into());
                    }
                    if v & 0x2000 != 0 && self.ctl & 0x2000 == 0 {
                        self.crc.tx = 0;
                        self.crc.rx = 0;
                    }
                    if v & 0x2000 == 0 {
                        self.crc.sending = false;
                    }
                    if self.clear_fault {
                        self.fault = false;
                        self.clear_fault = false;
                    }
                    if self.pending.is_some() && (v ^ self.ctl) & !0x1000 != 0 {
                        return Err("SPI1 reconfigured during transfer".into());
                    }
                    self.ctl = v;
                }
                Ok(self.ctl)
            }
            4 if v & !0xe7 == 0 => {
                if w.is_some() {
                    self.interrupts = v
                }
                Ok(self.interrupts)
            }
            8 if w == Some(0) => {
                self.crc.error = false;
                self.clear_fault = self.fault;
                Ok(0)
            }
            8 if w.is_none() => {
                self.clear_fault = self.fault;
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
            12 if self.ctl & 4 == 0 && v < 1 << self.bits() && self.tx.is_none() => {
                self.tx = Some(self.order(v as u16));
                Ok(0)
            }
            12 if self.ctl & 64 != 0 && self.pending.is_none() && v < 1 << self.bits() => {
                let cycles = (self.bits() as u64 * 2) << ((self.ctl >> 3) & 7);
                self.pending = Some((now + cycles, self.order(v as u16)));
                Ok(0)
            }
            _ => Err(format!("unsupported SPI1 +{a:#x} {w:x?}")),
        }
    }
    fn bit_period(&self) -> u64 {
        let c = self.clock & 4095;
        let (low, high) = match self.clock >> 14 {
            0 => (c, c),
            2 => (2 * c, c),
            _ => (16 * c, 9 * c),
        };
        let (other_low, other_high) = self.peer_clock.unwrap_or((low, high));
        u64::from(low.max(other_low)) + u64::from(high.min(other_high))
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
        self.event = Some((now + clocks * self.bit_period(), event));
        Ok(())
    }
    pub(super) fn i2c_access(
        &mut self,
        now: u64,
        a: u32,
        w: Option<u32>,
        dma_end: bool,
    ) -> Result<u32, String> {
        let v = w.unwrap_or_default();
        match a {
            0 if v == 0x8000 => {
                self.reset_i2c();
                self.cr = v;
                Ok(v)
            }
            0 if v & !0x1ff1 == 0 => {
                if w.is_some() {
                    if v & 0x300 != 0 && (v & 1 == 0 || v & 0x300 == 0x300) {
                        return Err(format!("unsupported I2C1 CTLR1 {v:#x}"));
                    }
                    if self.slave.host.is_some() && v & 0x300 != 0 {
                        return Err("I2C1 host already active".into());
                    }
                    if self.slave.stop_seen {
                        self.sr &= !16;
                        self.slave.stop_seen = false;
                    }
                    if v & 0x1000 != 0 && v & 0x20 == 0 {
                        return Err("I2C1 PEC requires ENPEC".into());
                    }
                    if v & 4096 == 0 || self.cr & 4096 == 0 {
                        self.slave.defer_pec = v & 0x1800 == 0x1800;
                    }
                    if v & 1 == 0 {
                        self.sr &= !512;
                    }
                    self.cr = v;
                    if v & 0x1000 != 0 && self.status & 7 == 7 && self.event.is_none() {
                        self.cr &= !4096;
                        self.queue(now, Event::Write(self.slave.pec))?;
                        return Ok(self.cr);
                    }
                    if v & 4096 != 0 && self.status & 4 != 0 {
                        self.i2c.resume(now);
                    }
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
            8 | 12 if v & !(if a == 8 { 0xc3ff } else { 255 }) == 0 => {
                let slot = &mut self.slave.own[((a - 8) / 4) as usize];
                if w.is_some() {
                    *slot = v;
                }
                Ok(*slot)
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
                    self.slave.stop_seen = self.sr & 16 != 0;
                    self.seen = self.sr & 2 != 0;
                }
                Ok(self.sr)
            }
            24 if w.is_none() => {
                if self.seen {
                    self.seen = false;
                    self.sr &= !2;
                    if self.status & 1 == 0 {
                        if self.status & 4 != 0 {
                            self.sr |= 128;
                        } else {
                            self.i2c.resume(now);
                        }
                    } else if self.status & 4 != 0 {
                        self.sr |= 128;
                    } else {
                        self.queue(now, Event::Read)?;
                    }
                }
                Ok(self.status | u32::from(self.slave.pec) << 8)
            }
            16 if w.is_some() && v <= 255 && self.status & 7 == 6 && self.sr & 128 != 0 => {
                self.data = v as u8;
                self.sr &= !132;
                self.i2c.resume(now);
                Ok(0)
            }
            16 if w.is_some() && v <= 255 && self.sr & 0x89 != 0 => {
                let e = if self.sr & 1 != 0 {
                    Event::Address((v >> 1) as u8, v & 1 != 0)
                } else {
                    Event::Write(v as u8)
                };
                self.address_low = self.sr & 8 != 0;
                self.queue(now, e)?;
                self.sr = 0;
                Ok(0)
            }
            16 if w.is_none() && self.sr & 64 != 0 => {
                let data = self.data;
                let full = self.shift.is_some();
                if let Some(next) = self.shift.take() {
                    self.data = next;
                    self.sr &= !4;
                } else {
                    self.sr &= !64;
                }
                if self.status & 1 == 0 {
                    self.i2c.resume(now);
                } else if self.event.is_none()
                    && self.cr & 0x300 == 0
                    && self.status != 0
                    && !(dma_end && self.cr2 & 4096 != 0)
                    && (full || self.cr & 1024 != 0)
                {
                    self.queue(now, Event::Read)?;
                }
                Ok(data.into())
            }
            _ => Err(format!("unsupported I2C1 +{a:#x} {w:x?}")),
        }
    }
    pub(super) fn request(&self, addr: u32, tx: bool) -> bool {
        if addr == SPI_DR {
            (self.ctl & 64 != 0 || tx && self.ctl & 4 == 0)
                && self.interrupts & (1 << u32::from(tx)) != 0
                && self.stat() & if tx { 2 } else { 1 } != 0
        } else {
            self.cr2 & 2048 != 0 && self.sr & if tx { 128 } else { 64 } != 0
        }
    }
    pub(crate) fn events(
        &mut self,
        now: u64,
        spi: bool,
        i2c: bool,
        dma_end: bool,
    ) -> Result<(), String> {
        self.host_events(now, i2c);
        while self.burst.as_ref().is_some_and(|b| b.due() <= now) {
            let mut burst = self.burst.take().unwrap();
            let mut result = None;
            if spi && self.ctl & 68 == 64 && self.ctl & 0x300 != 0x300 {
                let word = burst.transfer.words[burst.words.len()];
                if self.ctl & 0xc000 != 0x8000 && self.ctl & 1024 == 0 {
                    result = if self.crc.sending {
                        Some(self.order(self.crc.tx))
                    } else {
                        self.tx.take()
                    };
                }
                if self.ctl & 0xc000 != 0xc000 {
                    self.receive_frame(result, word)?;
                }
                self.frames += 1;
            }
            burst.words.push(result);
            if burst.words.len() == burst.transfer.words.len() {
                self.replies.push_back(SpiResult {
                    bus: 1,
                    words: burst.words,
                });
            } else {
                self.burst = Some(burst);
            }
        }
        if let Some((due, word)) = self.pending
            && spi
            && due <= now
        {
            self.pending = None;
            let r = self.spi.exchange(word, self.bits());
            self.frames += 1;
            if self.ctl & 0xc000 == 0 {
                self.receive_frame(Some(word), r)?;
                if self.crc.sending {
                    let cycles = (u64::from(self.bits()) * 2) << ((self.ctl >> 3) & 7);
                    self.pending = Some((due + cycles, self.order(self.crc.tx)));
                }
            }
        }
        if let Some((due, e)) = self.event
            && i2c
            && due <= now
        {
            self.event = None;
            if std::mem::take(&mut self.arbitration_lost) {
                self.sr = 512;
                self.status = 2;
                self.address_low = false;
                self.seen = false;
                return Ok(());
            }
            let reply = self.i2c.exchange(e);
            if reply == Reply::Nack {
                self.sr = 1 << 10;
                return Ok(());
            }
            match e {
                Event::Start | Event::Restart => {
                    if e == Event::Start {
                        self.slave.pec = 0;
                    }
                    self.cr &= !(256 | 4096);
                    self.status = 3;
                    self.sr = 1;
                }
                Event::Address(addr, read) => {
                    self.pec_byte(addr << 1 | u8::from(read));
                    self.status = if read { 3 } else { 7 };
                    self.sr = if addr & 0x7c == 0x78 && !read { 8 } else { 2 };
                }
                Event::Write(byte) => {
                    self.pec_byte(byte);
                    if self.address_low {
                        self.address_low = false;
                        self.sr = 2;
                    } else if self.cr & 0x1020 == 0x1020 {
                        self.cr &= !4096;
                        self.queue(now, Event::Write(self.slave.pec))?;
                        return Ok(());
                    } else {
                        self.sr = 132;
                    }
                }
                Event::Read => {
                    if let Reply::Byte(b) = reply {
                        self.pec_byte(b);
                        let check = self.check_pec_now();
                        if check {
                            self.cr &= !4096;
                        }
                        let full = self.sr & 64 != 0;
                        if full {
                            self.shift = Some(b);
                            self.sr |= 4;
                        } else {
                            self.data = b;
                            self.sr = 64;
                        }
                        if check && self.slave.pec != 0 {
                            self.sr |= 4096;
                        }
                        let ack = !check
                            && !(dma_end && self.cr2 & 0x1800 == 0x1800)
                            && (self.cr & 1024 != 0 || (!full && self.cr & 2048 != 0));
                        self.i2c.exchange(Event::Ack(ack));
                        if ack && !full && self.cr & 512 == 0 && self.cr2 & 2048 == 0 {
                            self.queue(now, Event::Read)?;
                        }
                    }
                }
                Event::Stop => {
                    self.cr &= !512;
                    self.status = 0;
                    self.sr &= 0xff40;
                }
                Event::Ack(_) => return Err("invalid I2C1 ACK phase".into()),
            }
            if self.cr & 512 != 0 {
                self.i2c.exchange(Event::Stop);
                self.cr &= !512;
                self.status = 0;
                self.sr &= 0xff40;
            }
        }
        Ok(())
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
                self.buses.i2c_access(self.cycles, a & 1023, w, false)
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
                    || (b.fault || b.overrun || b.crc.error) && b.interrupts & 32 != 0),
        );
        p.line(
            30,
            self.apb1 & I2C != 0
                && b.cr2 & 512 != 0
                && (b.sr & 31 != 0 || b.cr2 & 1024 != 0 && b.sr & 192 != 0),
        );
        p.line(
            31,
            self.apb1 & I2C != 0 && b.cr2 & 256 != 0 && b.sr & 0xff00 != 0,
        );
    }
}

use mimop::bus_component::BusSignal::{self, *};

// XIAO numbers use 16-pin banks and extend PC through PC19.
pub(crate) fn remap(p: u8, s: BusSignal) -> Option<u32> {
    Some(match (s, p) {
        (Sck, 5) | (Miso, 6) | (Mosi, 7) => 0,
        (Scl, 48) | (Sda, 49) => 2,
        (Scl, 51) | (Sda, 50) => 3,
        (Scl, 49) | (Sda, 48) => 4,
        (Scl, 50) | (Sda, 51) => 5,
        _ => return None,
    })
}
impl Fabric {
    pub(crate) fn linked(&self, p: u8, s: BusSignal) -> bool {
        let bank = usize::from((p / 16).min(2));
        let pin = p as usize - bank * 16;
        if pin >= 24 || self.apb2 & !self.rst2 & (IOPAEN << bank) == 0 {
            return false;
        }
        let gpio = &self.gpio[bank];
        match s {
            Sck | Miso | Mosi => {
                self.apb2 & !self.rst2 & SPI != 0
                    && remap(p, s) == Some(self.pcfr & 3)
                    && if s == Miso {
                        gpio.input(pin)
                    } else {
                        gpio.af_output(pin)
                    }
            }
            Scl | Sda => {
                let r = self.pcfr >> 2 & 7;
                self.apb1 & !self.rst1 & I2C != 0
                    && remap(p, s) == Some(if r >= 6 { r - 2 } else { r })
                    && gpio.af_output(pin)
            }
            _ => self.pads[bank][pin].output_enabled,
        }
    }
    pub(crate) fn links(&mut self) {
        use mimop::components::spi_target::{SpiComponent, SpiLinks};
        if self.buses.spi.has_routes() {
            let mut spi = std::mem::take(&mut self.buses.spi);
            spi.refresh_links(|r| SpiLinks {
                sck: self.linked(r.sck as u8, Sck),
                mosi: r.mosi.is_some_and(|p| self.linked(p as u8, Mosi)),
                miso: r.miso.is_some_and(|p| self.linked(p as u8, Miso)),
            });
            let levels = (0..52).fold(0u64, |bits, p| {
                let bank = (p / 16).min(2);
                bits | (u64::from(self.pads[bank][p - bank * 16].high) << p)
            });
            for i in 0..spi.components().len() {
                if let Some(cs) = spi.components()[i].cs {
                    spi.set_cs_level(cs, levels.checked_shr(cs.into()).unwrap_or(0) & 1 != 0);
                }
                if let Some(SpiComponent::St7789(display)) = spi.component_mut(i) {
                    display.pads(levels);
                }
            }
            self.buses.spi = spi;
        }
        if self.buses.i2c.port.has_routes() {
            let mut port = std::mem::take(&mut self.buses.i2c.port);
            port.refresh_links(|r| self.linked(r.scl as u8, Scl) && self.linked(r.sda as u8, Sda));
            self.buses.i2c.port = port;
        }
    }
}

impl Buses {
    pub(super) fn valid(&self) -> bool {
        use mimop::state::RestoreState;
        self.burst.as_ref().is_none_or(|b| {
            b.transfer.validate().is_ok()
                && b.words.len() < b.transfer.words.len()
                && b.frame_ticks != 0
        }) && self.spi.validate_restored().is_ok()
            && self.i2c.validate_restored().is_ok()
            && self.slave.host.is_some() == self.i2c.owner().is_some()
            && self.ctl & !0xffff == 0
            && self.interrupts & !0xe7 == 0
            && self.clock & !0xcfff == 0
            && self.cr2 & !0x1f3f == 0
            && !matches!(self.event, Some((_, Event::Ack(_))))
    }
}

impl Fabric {
    pub(crate) fn host_spi(&mut self, transfer: SpiTransfer) -> Result<(), InputError> {
        transfer.validate()?;
        if transfer.bus != 1 || self.buses.burst.is_some() || self.buses.pending.is_some() {
            return Err(InputError::Unsupported("SPI1 unavailable".into()));
        }
        let bits = self.buses.bits();
        if bits == 8 && transfer.words.iter().any(|&w| w > 255) {
            return Err(InputError::InvalidArgument("SPI1 byte width".into()));
        }
        let burst = Burst {
            transfer,
            start: self.cycles,
            frame_ticks: 48000000 / self.div() * u64::from(bits),
            words: Vec::new(),
        };
        self.due = self.due.min(burst.due());
        self.buses.burst = Some(Box::new(burst));
        self.due = self.due.min(self.spi_edge_due());
        self.resolve().map_err(InputError::Unsupported)?;
        Ok(())
    }
    pub(super) fn host_select(&self) -> Option<usize> {
        (self.buses.burst.is_some() && self.buses.ctl & 512 == 0)
            .then(|| [4, 45, 12, 52][(self.pcfr & 3) as usize])
    }
    pub(super) fn spi_edge_due(&self) -> u64 {
        let b = &self.buses;
        if self.apb2 & SPI == 0 || b.pending.is_none() && b.burst.is_none() {
            return u64::MAX;
        }
        let [_, clk, _, out] = pin_functions::SPI_PADS[(self.pcfr & 3) as usize];
        if let Some((end, _)) = b.pending {
            if ![clk, out]
                .into_iter()
                .any(|p| self.gpio[p / 24].af_output(p % 24))
            {
                return u64::MAX;
            }
            let half = 1u64 << ((b.ctl >> 3) & 7);
            return end.saturating_sub(end.saturating_sub(self.last + 1) / half * half);
        }
        if let Some(burst) = &b.burst {
            let hz = u64::from(burst.transfer.hz);
            let clock = 48000000 / self.div();
            let edge = self.last.saturating_sub(burst.start) * 2 * hz / clock + 1;
            return burst.start + (edge * clock).div_ceil(2 * hz);
        }
        u64::MAX
    }
    pub(super) fn peer_clock(&self) -> Option<(usize, bool)> {
        let burst = self.buses.burst.as_ref()?;
        let p = pin_functions::SPI_PADS[(self.pcfr & 3) as usize][1];
        let edges = self.last.saturating_sub(burst.start) * 2 * u64::from(burst.transfer.hz)
            / (48000000 / self.div());
        Some((p, (self.buses.ctl & 2 != 0) ^ (edges & 1 != 0)))
    }
    pub(super) fn spi_nss(&mut self, af: &mut [[Option<bool>; 24]; 3]) -> Result<(), String> {
        if self.apb2 & SPI == 0 {
            return Ok(());
        }
        let pad = pin_functions::SPI_PADS[(self.pcfr & 3) as usize][0];
        let (bank, pin) = (pad / 24, pad % 24);
        let b = &mut self.buses;
        if b.ctl & 68 == 68 {
            let low = self.external[bank][pin] == Drive::Low
                || self.external[bank][pin] == Drive::PullDown;
            if (b.ctl & 512 != 0 && b.ctl & 256 == 0)
                || b.ctl & 512 == 0 && (low || b.burst.is_some())
            {
                b.ctl &= !68;
                b.fault = true;
                b.pending = None;
            }
        }
        if b.ctl & 68 == 68 {
            let [_, clk, _, out] = pin_functions::SPI_PADS[(self.pcfr & 3) as usize];
            let (word, edges) = b.pending.map_or((0, 0), |(end, word)| {
                let left = end
                    .saturating_sub(self.last)
                    .div_ceil(1 << ((b.ctl >> 3) & 7));
                (word, (2 * u64::from(b.bits())).saturating_sub(left))
            });
            let bit = edges.saturating_sub(u64::from(b.ctl & 1)) / 2;
            let data = word & (1 << (u64::from(b.bits() - 1).saturating_sub(bit))) != 0;
            for (p, high) in [(clk, (b.ctl & 2 != 0) ^ (edges & 1 != 0)), (out, data)] {
                if p == out && (b.ctl & 0xc000 == 0x8000 || b.ctl & 1024 != 0) {
                    continue;
                }
                if self.gpio[p / 24].af_output(p % 24) && af[p / 24][p % 24].replace(high).is_some()
                {
                    return Err("SPI1 output conflict".into());
                }
            }
        }
        if b.ctl & 0x204 == 4
            && b.interrupts & 4 != 0
            && self.gpio[bank].af_output(pin)
            && af[bank][pin].replace(b.ctl & 64 == 0).is_some()
        {
            return Err("SPI1 NSS conflict".into());
        }
        Ok(())
    }
}

impl crate::System {
    /// Set the other master's SCL low and high durations in HCLK cycles between bytes.
    pub fn i2c_peer_clock(&mut self, phases: Option<(u32, u32)>) -> Result<(), String> {
        if self.bus.buses.event.is_some() || matches!(phases, Some((0, _) | (_, 0))) {
            return Err("I2C1 peer clock requires positive phases between bytes".into());
        }
        self.bus.buses.peer_clock = phases;
        Ok(())
    }
    /// Drive the active-low SMBALERT wire. The host services the alert response address.
    pub fn smbus_alert(&mut self, asserted: bool) -> Result<(), String> {
        let b = &mut self.bus.buses;
        if asserted && !b.alert && b.cr & 1 != 0 && self.bus.apb1 & I2C != 0 {
            b.sr |= 0x8000;
        }
        b.alert = asserted;
        self.bus.bus_lines(&mut self.hart.pfic);
        Ok(())
    }
    /// Supply the competing master's byte before the first bit of the current address or write.
    pub fn i2c_contend(&mut self, peer: u8) -> Result<(), String> {
        let b = &mut self.bus.buses;
        let Some((due, event)) = b.event else {
            return Err("I2C1 idle".into());
        };
        let byte = match event {
            Event::Address(addr, read) => addr << 1 | u8::from(read),
            Event::Write(data) => data,
            _ => return Err("I2C1 contention requires transmitted data".into()),
        };
        if b.arbitration_lost {
            return Err("I2C1 arbitration already decided".into());
        }
        if peer < byte {
            let period = b.bit_period();
            let bits = u64::from((peer ^ byte).leading_zeros()) + 1;
            let loss = due.saturating_sub((9 - bits) * period);
            if loss <= self.bus.cycles {
                return Err("I2C1 arbitration bit already sent".into());
            }
            b.event = Some((loss, event));
            b.arbitration_lost = true;
            self.bus.due = self.bus.deadline();
        }
        Ok(())
    }
    /// Release BUSY on the winning master's STOP.
    pub fn i2c_peer_stop(&mut self) -> Result<(), String> {
        let b = &mut self.bus.buses;
        if b.status != 2 || b.slave.host.is_some() {
            return Err("I2C1 has no external winner".into());
        }
        b.i2c.exchange(Event::Stop);
        b.status = 0;
        Ok(())
    }
}
