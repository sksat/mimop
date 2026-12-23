//! RM0433 §36. Compression is private until a deadline or an AHB wait state.
use crate::crypto;
use serde::{Deserialize, Serialize};
#[cfg(test)]
mod tests;
// All HCLK prescalers divide 512. Fractional cycles survive clock changes and Stop.
const UNIT: u64 = 512;
pub fn implemented(offset: u32) -> bool {
    offset.is_multiple_of(4) && matches!(offset, 0..=0x24 | 0xf8..=0x1cc | 0x310..=0x32c)
}
fn swap(cr: u32, v: u32) -> u32 {
    match cr >> 4 & 3 {
        0 => v,
        1 => v.rotate_left(16),
        2 => v.swap_bytes(),
        _ => v.reverse_bits(),
    }
}
const MODE: u32 = 64;
const LONG: u32 = 1 << 16;
const LATCH: u32 = MODE | LONG | 128 | 1 << 18;
const DMA: u32 = 8;
const MULTI: u32 = 1 << 13;
const CONTROL: u32 = LATCH | DMA | MULTI | 48;
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
enum Phase {
    #[default]
    Plain,
    Key,
    Message,
    Outer,
    Done,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hash {
    cr: u32,
    latched: u32,
    din: u32,
    nblw: u32,
    imr: u32,
    flags: u32,
    phase: Phase,
    blocks: u64,
    state: [u32; 8],
    inner: [u32; 8],
    fifo: [u32; 16],
    words: u32,
    dma_input: bool,
    work_left: u64,
    start: u64,
    divider: u64,
}
impl Default for Hash {
    fn default() -> Self {
        Self {
            cr: 0,
            latched: 0,
            din: 0,
            nblw: 0,
            imr: 0,
            flags: 1,
            phase: Phase::Plain,
            blocks: 0,
            state: crypto::initial(0),
            inner: [0; 8],
            fifo: [0; 16],
            words: 0,
            dma_input: false,
            work_left: 0,
            start: 0,
            divider: 0,
        }
    }
}
impl Hash {
    fn algo(&self) -> u32 {
        (self.latched >> 7 & 1) | (self.latched >> 17 & 2)
    }
    fn size(&self) -> usize {
        [5, 4, 7, 8][self.algo() as usize]
    }
    // Table 303 excludes FIFO loading from the computation phase.
    fn cost(&self) -> u64 {
        if self.algo() == 0 { 66 } else { 50 }
    }
    fn remaining(&self, now: u64) -> u64 {
        let rate = UNIT.checked_div(self.divider).unwrap_or(0);
        self.work_left
            .saturating_sub(now.saturating_sub(self.start).saturating_mul(rate))
    }
    pub fn clock(&mut self, now: u64, div: u64) {
        if div != self.divider {
            self.work_left = self.remaining(now);
            self.divider = div;
            self.start = now
        }
    }
    pub fn deadline(&self) -> Option<u64> {
        (self.work_left != 0 && self.divider != 0).then(|| {
            self.start
                .saturating_add((self.work_left * self.divider).div_ceil(UNIT))
        })
    }
    pub fn irq(&self) -> bool {
        self.flags & self.imr != 0
    }
    pub fn request(&self) -> bool {
        self.cr & DMA != 0 && self.work_left == 0 && self.phase != Phase::Done
    }
    fn nbw(&self) -> u32 {
        self.words.saturating_sub(u32::from(!self.dma_input)) & 15
    }
    fn digest(&self) -> [u32; 8] {
        let mut d = self.state;
        d[self.size()..].fill(0);
        if self.algo() == 1 {
            d = d.map(u32::swap_bytes)
        }
        d
    }
    pub fn read(&mut self, o: u32) -> u32 {
        match o {
            0 => self.cr | self.nbw() << 8 | u32::from(self.words != 0 || self.dma_input) << 12,
            4 => self.din,
            8 => self.nblw,
            32 => self.imr,
            36 => self.flags | (self.cr & DMA) >> 1 | u32::from(self.work_left != 0) << 3,
            0x0c..=0x1c | 0x310..=0x32c => {
                self.finish();
                if self.flags & 2 == 0 {
                    0
                } else {
                    self.digest()[((o - if o < 32 { 12 } else { 0x310 }) / 4) as usize]
                }
            }
            0xf8..=0x1cc if self.flags & 1 != 0 => self.context(((o - 0xf8) / 4) as usize),
            _ => 0,
        }
    }
    #[cfg(test)]
    fn write(&mut self, o: u32, v: u32) -> Result<(), &'static str> {
        self.write_at(o, v, 0)
    }
    pub fn write_at(&mut self, o: u32, v: u32, now: u64) -> Result<(), &'static str> {
        match o {
            0 => {
                let old = self.cr;
                self.cr = v & CONTROL;
                if v & 4 != 0 {
                    self.latched = self.cr & LATCH;
                    self.phase = if v & MODE != 0 {
                        Phase::Key
                    } else {
                        Phase::Plain
                    };
                    self.clear_input();
                    self.state = crypto::initial(self.algo());
                    self.inner = [0; 8];
                    self.work_left = 0;
                    self.flags = 1;
                } else if old & DMA != 0 && v & DMA == 0 && self.work_left == 0 && self.dma_input {
                    self.flags |= 1
                }
            }
            4 => {
                self.finish();
                if self.phase == Phase::Done {
                    return Err("HASH DIN after digest without INIT");
                }
                let dma = self.cr & DMA != 0;
                if self.words == 15 && self.blocks >= u64::MAX / 512 {
                    return Err("HASH length overflow");
                }
                if self.words == 16 {
                    self.intermediate()?;
                    if !self.dma_input {
                        self.start = now;
                        self.work_left = self.cost() * UNIT;
                    }
                }
                self.flags = 0;
                self.din = v;
                self.dma_input = dma;
                self.fifo[self.words as usize] = swap(self.cr, v);
                self.words += 1;
                // The terminal DMA beat may still supply NBLW before this block commits.
                if dma && self.words == 16 {
                    self.start = now;
                    self.work_left = self.cost() * UNIT
                }
            }
            8 if v & 256 == 0 => self.nblw = v & 31,
            8 => self.finalize(now)?,
            32 => self.imr = v & 3,
            36 => self.flags &= v,
            0xf8..=0x1cc => self.restore(((o - 0xf8) / 4) as usize, v)?,
            _ => (),
        }
        Ok(())
    }
    #[cfg(test)]
    fn dma_complete(&mut self) -> Result<(), &'static str> {
        self.dma_complete_at(0)
    }
    pub fn dma_complete_at(&mut self, now: u64) -> Result<(), &'static str> {
        if self.cr & MULTI == 0 {
            self.cr &= !DMA;
            self.finalize(now)?
        }
        Ok(())
    }
    fn clear_input(&mut self) {
        self.fifo = [0; 16];
        self.words = 0;
        self.dma_input = false;
        self.blocks = 0;
    }
    fn short_key(&self) -> bool {
        matches!(self.phase, Phase::Key | Phase::Outer) && self.latched & LONG == 0
    }
    fn block(&self) -> [u8; 64] {
        let mut b = [0; 64];
        for (chunk, x) in b.chunks_exact_mut(4).zip(self.fifo) {
            chunk.copy_from_slice(&x.to_be_bytes())
        }
        b
    }
    fn intermediate(&mut self) -> Result<(), &'static str> {
        if self.short_key() {
            return Err("HASH key exceeds 64 bytes without LKEY");
        }
        if self.blocks >= u64::MAX / 512 {
            return Err("HASH length overflow");
        }
        self.compress_fifo();
        Ok(())
    }
    fn compress_fifo(&mut self) {
        let b = self.block();
        crypto::compress(self.algo(), &mut self.state, &b);
        self.blocks += 1;
        self.words = 0;
        self.fifo = [0; 16];
    }
    pub fn finish(&mut self) {
        if self.work_left == 0 {
            return;
        }
        // With MDMAT and a partial word, the next DIN or DCAL disambiguates
        // a full intermediate block from a padded final block.
        if self.words == 16
            && self.dma_input
            && !self.short_key()
            && !(self.cr & MULTI != 0 && self.nblw != 0)
        {
            self.compress_fifo()
        }
        self.work_left = 0;
        self.flags = if self.phase == Phase::Done { 3 } else { 1 };
    }
    fn padded(&mut self, mut b: [u8; 64], bits: usize) -> u64 {
        let a = self.algo();
        let len = self.blocks * 512 + bits as u64;
        let extra = bits >= 448;
        if bits < 512 {
            b[bits / 8] |= 128 >> (bits % 8)
        }
        if extra {
            crypto::compress(a, &mut self.state, &b);
            b = [0; 64];
            if bits == 512 {
                b[0] = 128
            }
        }
        b[56..].copy_from_slice(&if a == 1 {
            len.to_le_bytes()
        } else {
            len.to_be_bytes()
        });
        crypto::compress(a, &mut self.state, &b);
        1 + u64::from(extra)
    }
    fn finalize(&mut self, now: u64) -> Result<(), &'static str> {
        if self.phase == Phase::Done {
            return Err("HASH DCAL after digest without INIT");
        }
        let pending = self.remaining(now);
        // An in-flight last DMA block already paid part of the finalization cost.
        let overlap = self.words == 16 && self.dma_input && (pending != 0 || !self.short_key());
        if self.dma_input && self.words == 0 && self.nblw != 0 {
            return Err("HASH NBLW after committed DMA block");
        }
        let bits = (self.words * 32).saturating_sub((32 - self.nblw) % 32) as usize;
        if self.blocks >= u64::MAX / 512 && bits == 512 {
            return Err("HASH length overflow");
        }
        // RM0433 §36.4.4: after swapping, M[0] is the most significant bit.
        let mut b = self.block();
        if !bits.is_multiple_of(8) {
            b[bits / 8] &= 0xff << (8 - bits % 8)
        }
        b[bits.div_ceil(8)..].fill(0);
        let mut work = 0;
        if !self.short_key() {
            work += self.padded(b, bits)
        }
        match self.phase {
            Phase::Key | Phase::Outer => {
                if !self.short_key() {
                    b = [0; 64];
                    for (c, x) in b.chunks_exact_mut(4).zip(self.digest()) {
                        c.copy_from_slice(&x.to_be_bytes())
                    }
                }
                let outer = self.phase == Phase::Outer;
                self.state = crypto::initial(self.algo());
                crypto::compress(
                    self.algo(),
                    &mut self.state,
                    &b.map(|x| x ^ if outer { 0x5c } else { 0x36 }),
                );
                work += 1;
                self.clear_input();
                self.blocks = 1;
                if outer {
                    self.fifo[..8].copy_from_slice(&self.inner);
                    work += self.padded(self.block(), self.size() * 32);
                    self.phase = Phase::Done
                } else {
                    self.phase = Phase::Message
                }
            }
            Phase::Message => {
                self.inner = self.digest();
                self.state = crypto::initial(self.algo());
                self.phase = Phase::Outer
            }
            _ => self.phase = Phase::Done,
        }
        if self.phase != Phase::Message {
            self.clear_input()
        }
        self.flags = 0;
        self.start = now;
        self.work_left = pending + (work - u64::from(overlap)) * self.cost() * UNIT;
        Ok(())
    }
    // Private CSR encoding. CSR0 identifies the format, 1..5 describe the stream,
    // 6..13 are the chaining value, 22..37 the FIFO, 38..45 the inner digest.
    // CSR4 preserves the CPU lookahead word when NBW=0 permits skipping the FIFO.
    fn context(&self, i: usize) -> u32 {
        match i {
            0 => 2,
            1 => self.words | u32::from(self.dma_input) << 5 | (self.phase as u32) << 6,
            2 => self.blocks as u32,
            3 => (self.blocks >> 32) as u32,
            4 => self.din,
            5 => self.latched,
            6..=13 if self.blocks != 0 || self.phase == Phase::Done => self.state[i - 6],
            22..=37 => self.fifo[i - 22],
            38..=45 => self.inner[i - 38],
            _ => 0,
        }
    }
    fn restore(&mut self, i: usize, v: u32) -> Result<(), &'static str> {
        const BAD: &str = "HASH unsupported CSR encoding";
        if self.work_left != 0 {
            return Err("HASH context write while busy");
        }
        match i {
            1 if v <= 256 && v & 31 <= 16 => {
                self.words = v & 31;
                self.dma_input = v & 32 != 0;
                self.phase = match v >> 6 {
                    0 => Phase::Plain,
                    1 => Phase::Key,
                    2 => Phase::Message,
                    3 => Phase::Outer,
                    _ => Phase::Done,
                };
                if self.phase != Phase::Done
                    && (self.phase == Phase::Plain) != (self.latched & MODE == 0)
                {
                    return Err(BAD);
                }
            }
            2 => self.blocks = u64::from(v),
            3 if v < 1 << 23 => {
                self.blocks = u64::from(self.blocks as u32) | u64::from(v) << 32;
                if self.blocks >= u64::MAX / 512 || self.phase == Phase::Done && self.blocks != 0 {
                    return Err(BAD);
                }
                if self.short_key() && self.blocks != 0
                    || self.phase == Phase::Message && self.blocks == 0
                {
                    return Err(BAD);
                }
            }
            4 => {
                self.din = v;
                if self.words == 1 && !self.dma_input {
                    self.fifo[0] = swap(self.cr, v)
                }
            }
            6..=13 if self.blocks != 0 || self.phase == Phase::Done => self.state[i - 6] = v,
            22..=37 if i - 22 < self.words as usize => self.fifo[i - 22] = v,
            38..=45
                if i - 38 < self.size()
                    && (self.phase == Phase::Outer
                        || self.phase == Phase::Done && self.latched & MODE != 0) =>
            {
                self.inner[i - 38] = v
            }
            _ if self.context(i) == v => (),
            _ => return Err(BAD),
        }
        Ok(())
    }
    pub fn valid(&self, now: u64, div: u64) -> bool {
        self.cr & !CONTROL == 0
            && self.latched & !LATCH == 0
            && self.flags <= 3
            && self.imr <= 3
            && self.nblw <= 31
            && self.words <= 16
            && self.blocks <= u64::MAX / 512
            && (self.blocks < u64::MAX / 512 || self.words < 16)
            && (self.blocks != 0
                || self.phase == Phase::Done
                || self.state == crypto::initial(self.algo()))
            && (!self.short_key() || self.blocks == 0)
            && self.fifo[self.words as usize..].iter().all(|&w| w == 0)
            && (self.inner == [0; 8]
                || self.latched & MODE != 0 && matches!(self.phase, Phase::Outer | Phase::Done))
            && self.inner[self.size()..].iter().all(|&w| w == 0)
            && self.start <= now
            && self.divider == div
            && (self.phase != Phase::Done || self.blocks == 0 && !self.dma_input)
            && (self.work_left == 0
                || self.words == 0
                || (self.words == 1 && !self.dma_input || self.words == 16 && self.dma_input)
                    && self.work_left <= self.cost() * UNIT)
            && self.work_left <= 5 * self.cost() * UNIT
            && (self.work_left == 0 || self.flags == 0 && self.remaining(now) > 0)
            && (self.flags & 2 == 0 || self.phase == Phase::Done)
            && (self.phase != Phase::Done || self.words == 0)
            && (self.phase == Phase::Done
                || (self.phase == Phase::Plain) == (self.latched & MODE == 0))
    }
}
