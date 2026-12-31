//! DMA1 transfers between ADC1, USART, SPI1 or I2C1 DATAR and memory, RM §§9.2.3, 9.3.
use super::*;

const INTFR: u32 = 0;
const INTFCR: u32 = 4;
const FIRST: u32 = 8;
const STRIDE: u32 = 20;
const CFGR: u32 = 0;
const CNTR: u32 = 4;
const PADDR: u32 = 8;
const MADDR: u32 = 12;
const EN: u32 = 1;
const DIR: u32 = 16;
const CIRC: u32 = 32;
const MINC: u32 = 128;
const PL: u32 = 3 << 12;
const GIF: u32 = 1;
const TCIF: u32 = 2;
const HTIF: u32 = 4;
const TEIF: u32 = 8;
const FLAGS: u32 = TCIF | HTIF | TEIF;
// RM §9.2.3. The same channel can receive several timer event sources.
const TIMER_EVENTS: [[u8; 8]; 2] = [
    [0, 2, 4, 16 | 64, 1, 8, 0, 0],
    [8, 1, 0, 0, 2, 0, 4 | 16, 64],
];
fn timer_index(addr: u32) -> Option<usize> {
    match addr & !1023 {
        0x40012c00 => Some(0),
        0x40000000 => Some(1),
        _ => None,
    }
}
const ADC_DR: u32 = 0x4001244c;
const MEM2MEM: u32 = 1 << 14;
const PINC: u32 = 64;
const PSIZE: u32 = 3 << 8;
const MSIZE: u32 = 3 << 10;
const CONFIG: u32 = MEM2MEM | PINC | PSIZE | MSIZE | EN | FLAGS | DIR | CIRC | MINC | PL;
const IRQ: [u8; 8] = [22, 23, 24, 25, 26, 27, 28, 44];
// Channel order, (USART index, memory to peripheral).
const REQUEST: [(usize, bool); 8] = [
    (3, true),
    (2, true),
    (2, false),
    (0, true),
    (0, false),
    (1, false),
    (1, true),
    (3, false),
];

#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Channel {
    cfg: u32,
    count: u32,
    initial: u32,
    peripheral: u32,
    memory: u32,
    flags: u32,
    requested: bool,
}

impl Channel {
    fn enabled(&self) -> bool {
        self.cfg & EN != 0 && self.count != 0
    }

    fn valid(&self, i: usize) -> bool {
        self.cfg & !CONFIG == 0
            && self.cfg & PSIZE != PSIZE
            && self.cfg & MSIZE != MSIZE
            && self.cfg & (MEM2MEM | CIRC) != MEM2MEM | CIRC
            && self.count <= self.initial
            && self.initial <= 65535
            && self.flags & !FLAGS == 0
            && (!self.enabled() || self.supported(i))
    }

    fn supported(&self, i: usize) -> bool {
        if self.cfg & MEM2MEM != 0 {
            return true;
        }
        if self.cfg & PINC != 0 {
            return false;
        }
        let (uart, tx) = REQUEST[i];
        if let Some(t) = timer_index(self.peripheral) {
            return TIMER_EVENTS[t][i] != 0
                && (self.cfg & PSIZE == 256
                    || self.cfg & PSIZE == 512 && (52..=64).contains(&(self.peripheral & 1023)))
                && self.peripheral & 3 == 0;
        }
        if self.peripheral == ADC_DR {
            return i == 0 && self.cfg & (DIR | PSIZE) == 256;
        }
        if self.peripheral == I2C_DR && self.cfg & PSIZE != 0 {
            return false;
        }
        matches!(
            (self.peripheral, i, self.cfg & DIR != 0),
            (SPI_DR, 1, false) | (SPI_DR, 2, true) | (I2C_DR, 5, true) | (I2C_DR, 6, false)
        ) || self.peripheral == usart::BASE[uart] + usart::DATAR && (self.cfg & DIR != 0) == tx
    }

    fn endpoint(&self, peripheral: bool) -> (u32, usize) {
        let (base, inc, shift) = if peripheral {
            (self.peripheral, PINC, 8)
        } else {
            (self.memory, MINC, 10)
        };
        let width = 1 << ((self.cfg >> shift) & 3);
        let offset = if self.cfg & inc != 0 {
            (self.initial - self.count) * width
        } else {
            0
        };
        (base.wrapping_add(offset), width as usize)
    }
    fn fail(&mut self) {
        self.flags |= TEIF;
        self.cfg &= !EN;
        self.requested = false;
    }
    fn complete_transfer(&mut self) {
        self.count -= 1;
        if self.count == self.initial / 2 {
            self.flags |= HTIF
        }
        if self.count == 0 {
            self.flags |= TCIF;
            if self.cfg & CIRC != 0 {
                self.count = self.initial
            }
        }
    }
}

impl Fabric {
    pub(super) fn last_i2c_rx(&self) -> bool {
        let c = &self.dma[6];
        self.ahb & DMA1EN != 0 && c.peripheral == I2C_DR && c.enabled() && c.count == 1
    }
    pub(super) fn valid_dma(&self) -> bool {
        self.dma.iter().enumerate().all(|(i, c)| c.valid(i))
    }

    pub(super) fn dma_access(&mut self, a: u32, w: Option<u32>) -> Result<u32, String> {
        let v = w.unwrap_or(0);
        if a == INTFR && w.is_none() {
            return Ok(self.dma.iter().rev().fold(0, |r, c| {
                r << 4 | if c.flags != 0 { c.flags | GIF } else { 0 }
            }));
        }
        if a == INTFCR && w.is_some() {
            for (i, c) in self.dma.iter_mut().enumerate() {
                let mask = v >> (4 * i);
                c.flags &= if mask & GIF != 0 { 0 } else { !mask };
            }
            return Ok(0);
        }
        let offset = a.wrapping_sub(FIRST);
        let i = (offset / STRIDE) as usize;
        let c = self
            .dma
            .get_mut(i)
            .ok_or_else(|| format!("unsupported DMA1 +{a:#x}"))?;
        let reg = match offset % STRIDE {
            CFGR if v & !CONFIG == 0 => {
                if w.is_some() {
                    if c.cfg & EN != 0
                        && v & EN != 0
                        && (c.cfg ^ v) & (DIR | MINC | PINC | CIRC) != 0
                    {
                        return Err("DMA1 configuration while enabled".into());
                    }
                    let mut updated = c.clone();
                    if c.cfg & EN == 0 && v & EN != 0 {
                        updated.initial = c.count
                    }
                    updated.cfg = v;
                    if !updated.enabled() {
                        updated.requested = false;
                    }
                    if !updated.valid(i) {
                        return Err(format!(
                            "unsupported DMA1 channel {} request {:#x}",
                            i + 1,
                            c.peripheral
                        ));
                    }
                    *c = updated;
                }
                return Ok(c.cfg);
            }
            CNTR if v <= 65535 => {
                if w.is_some() && c.cfg & EN == 0 {
                    c.initial = v
                }
                &mut c.count
            }
            PADDR => &mut c.peripheral,
            MADDR => &mut c.memory,
            _ => return Err(format!("unsupported DMA1 +{a:#x} bits {v:#x}")),
        };
        if w.is_some() {
            if c.cfg & EN != 0 {
                return Err(format!("DMA1 channel {} enabled", i + 1));
            }
            *reg = v
        }
        Ok(*reg)
    }

    fn memory_copy(&mut self, i: usize) {
        let c = &mut self.dma[i];
        let tx = c.cfg & DIR != 0;
        let (src, n) = c.endpoint(!tx);
        let (dst, m) = c.endpoint(tx);
        let addr = src.wrapping_sub(SRAM) as usize;
        let dest = dst.wrapping_sub(SRAM) as usize;
        let data = self.ram.get(addr..addr + n).or_else(|| {
            let start = flash_offset(src)?;
            self.flash.get(start..start + n)
        });
        if src.is_multiple_of(n as u32)
            && dst.is_multiple_of(m as u32)
            && let Some(data) = data
            && dest + m <= self.ram.len()
        {
            let mut bytes = [0; 4];
            bytes[..n].copy_from_slice(data);
            self.ram[dest..dest + m].copy_from_slice(&bytes[..m]);
            c.complete_transfer();
        } else {
            c.fail();
        }
    }
    pub(super) fn dma_schedule(&mut self, p: &mut Pfic) -> Result<(), String> {
        let gated = self.ahb & DMA1EN == 0;
        for (t, map) in TIMER_EVENTS.iter().enumerate() {
            let pulses = self.tim[t].take_requests();
            if pulses != 0 && !gated {
                for (i, c) in self.dma.iter_mut().enumerate() {
                    if c.enabled() && map[i] & pulses != 0 && timer_index(c.peripheral) == Some(t) {
                        c.requested = true;
                    }
                }
            }
        }
        if !gated
            && self.cycles >= self.dma_ready
            && let Some(i) = self.dma_winner()
        {
            self.dma_ready = self.cycles + 1;
            if self.dma[i].cfg & MEM2MEM != 0 {
                self.memory_copy(i);
            } else {
                let (uart, _) = REQUEST[i];
                let c = &mut self.dma[i];
                c.requested = false;
                let tx = c.cfg & DIR != 0;
                let (addr, width) = c.endpoint(false);
                let (_, peripheral_width) = c.endpoint(true);
                let index = addr.wrapping_sub(SRAM) as usize;
                let ram = self.ram.get_mut(index..index + width);
                let memory = ram.as_deref().or_else(|| {
                    if tx {
                        let i = flash_offset(addr)?;
                        self.flash.get(i..i + width)
                    } else {
                        None
                    }
                });
                if let Some(src) = memory
                    && addr.is_multiple_of(width as u32)
                {
                    let mut buf = [0; 4];
                    let n = width.min(peripheral_width);
                    buf[..n].copy_from_slice(&src[..n]);
                    let w = tx.then_some(u32::from_le_bytes(buf));
                    let data = match c.peripheral {
                        a if timer_index(a).is_some() => {
                            let t = timer_index(a).unwrap();
                            self.tim[t].access(t, a & 1023, w)?
                        }
                        ADC_DR => self.adc.read_data(),
                        SPI_DR => self.buses.spi_access(self.cycles, 12, w)?,
                        I2C_DR => self.buses.i2c_access(self.cycles, 16, w, c.count == 1)?,
                        _ => self.serial[uart].access(self.cycles, usart::DATAR, w)?,
                    };
                    if !tx && let Some(dst) = ram {
                        dst.fill(0);
                        dst[..n].copy_from_slice(&data.to_le_bytes()[..n])
                    }
                    c.complete_transfer();
                    if tx {
                        self.resolve()?
                    }
                } else {
                    c.fail();
                }
            }
        }
        for (i, c) in self.dma.iter().enumerate() {
            p.line(IRQ[i], !gated && c.flags & c.cfg & FLAGS != 0);
        }
        Ok(())
    }

    pub(super) fn dma_due(&self) -> u64 {
        if self.ahb & DMA1EN != 0
            && (self.tim[..2].iter().any(Timer::requesting) || self.dma_winner().is_some())
        {
            self.dma_ready.max(self.cycles)
        } else {
            u64::MAX
        }
    }

    fn dma_winner(&self) -> Option<usize> {
        // Reverse iteration gives the lowest channel number the last equal maximum.
        (0..8)
            .rev()
            .filter(|&i| {
                let (uart, tx) = REQUEST[i];
                let c = &self.dma[i];
                c.enabled()
                    && (c.cfg & MEM2MEM != 0
                        || match c.peripheral {
                            a if timer_index(a).is_some() => {
                                c.requested && self.running(timer_index(a).unwrap())
                            }
                            ADC_DR => self.apb2 & ADC != 0 && self.adc.request(),
                            SPI_DR => {
                                self.apb2 & SPI != 0 && self.buses.request(SPI_DR, c.cfg & DIR != 0)
                            }
                            I2C_DR => {
                                self.apb1 & I2C != 0 && self.buses.request(I2C_DR, c.cfg & DIR != 0)
                            }
                            _ => self.clocked(uart) && self.serial[uart].request(tx),
                        })
            })
            .max_by_key(|&i| self.dma[i].cfg & PL)
    }
}
