//! DMA1 byte transfers between USART, SPI1 or I2C1 DATAR and memory, RM §§9.2.3, 9.3.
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
const CONFIG: u32 = EN | FLAGS | DIR | CIRC | MINC | PL;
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
}

impl Channel {
    fn enabled(&self) -> bool {
        self.cfg & EN != 0 && self.count != 0
    }

    fn valid(&self, i: usize) -> bool {
        self.cfg & !CONFIG == 0
            && self.count <= self.initial
            && self.initial <= 65535
            && self.flags & !FLAGS == 0
            && (!self.enabled() || self.supported(i))
    }

    fn supported(&self, i: usize) -> bool {
        let (uart, tx) = REQUEST[i];
        matches!(
            (self.peripheral, i, self.cfg & DIR != 0),
            (SPI_DR, 1, false) | (SPI_DR, 2, true) | (I2C_DR, 5, true) | (I2C_DR, 6, false)
        ) || self.peripheral == usart::BASE[uart] + usart::DATAR && (self.cfg & DIR != 0) == tx
    }

    fn complete_byte(&mut self) {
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
                    let mut updated = c.clone();
                    if c.cfg & EN == 0 && v & EN != 0 {
                        updated.initial = c.count
                    }
                    updated.cfg = v;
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

    pub(super) fn dma_schedule(&mut self, p: &mut Pfic) -> Result<(), String> {
        let gated = self.ahb & DMA1EN == 0;
        if !gated
            && self.cycles >= self.dma_ready
            && let Some(i) = self.dma_winner()
        {
            self.dma_ready = self.cycles + 1;
            let (uart, _) = REQUEST[i];
            let c = &mut self.dma[i];
            let tx = c.cfg & DIR != 0;
            let addr = c.memory.wrapping_add(if c.cfg & MINC != 0 {
                c.initial - c.count
            } else {
                0
            });
            let ram = self.ram.get_mut(addr.wrapping_sub(SRAM) as usize);
            let byte = if tx {
                ram.as_deref()
                    .copied()
                    .or_else(|| flash_offset(addr).map(|off| self.flash[off]))
            } else {
                ram.as_ref().map(|_| 0)
            };
            if let Some(value) = byte {
                let w = tx.then_some(value as u32);
                let data = match c.peripheral {
                    SPI_DR => self.buses.spi_access(self.cycles, 12, w)?,
                    I2C_DR => self.buses.i2c_access(self.cycles, 16, w)?,
                    _ => self.serial[uart].access(self.cycles, usart::DATAR, w)?,
                };
                if !tx && let Some(dst) = ram {
                    *dst = data as u8
                }
                c.complete_byte();
                if tx {
                    self.resolve()?
                }
            } else {
                c.flags |= TEIF;
                c.cfg &= !EN;
            }
        }
        for (i, c) in self.dma.iter().enumerate() {
            p.line(IRQ[i], !gated && c.flags & c.cfg & FLAGS != 0);
        }
        Ok(())
    }

    pub(super) fn dma_due(&self) -> u64 {
        if self.ahb & DMA1EN != 0 && self.dma_winner().is_some() {
            self.dma_ready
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
                    && match c.peripheral {
                        SPI_DR => {
                            self.apb2 & SPI != 0 && self.buses.request(SPI_DR, c.cfg & DIR != 0)
                        }
                        I2C_DR => {
                            self.apb1 & I2C != 0 && self.buses.request(I2C_DR, c.cfg & DIR != 0)
                        }
                        _ => self.clocked(uart) && self.serial[uart].request(tx),
                    }
            })
            .max_by_key(|&i| self.dma[i].cfg & PL)
    }
}
