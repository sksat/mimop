//! RM0390 §27 and RM0433 §52. Accept raw transitions or recovered unit intervals.
use mimop::time::Tick;
mod recovery;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Receiver {
    cr: u32,
    imr: u32,
    flags: u32,
    dr: Option<u32>,
    buffered: Option<u32>,
    packed: Option<u32>,
    csr: Option<u32>,
    control: u32,
    skip: bool,
    locked: bool,
    receiving: bool,
    block: Option<u16>,
    frame_sync: bool,
    history: u8,
    count: u8,
    preamble: u8,
    bits: u32,
    ui: u32,
    quiet: u32,
    retries: u8,
    recovery: Option<Box<recovery::Recovery>>,
}
impl Receiver {
    pub fn valid(&self) -> bool {
        self.count < 64
            && self.block.is_none_or(|n| n < 384)
            && self.ui <= 65535
            && self.preamble <= 3
            && self.cr & !0x37fff == 0
            && self.cr & 3 != 2
            && self.cr & 48 != 48
            && self.imr <= 127
            && self.flags <= 511
            && self.dr.is_some() == (self.flags & 1 != 0)
            && self.csr.is_some() == (self.flags & 2 != 0)
            && self.retries <= 63
            && self.recovery.as_ref().is_none_or(|r| r.valid())
    }
    pub fn irq(&self) -> bool {
        self.flags & self.imr & 63 != 0 || self.imr & 64 != 0 && self.flags & 0x1c0 != 0
    }
    /// Toggles at each preamble (RM0433 §52.3, RM0390 §27.3).
    pub fn frame_sync(&self) -> bool {
        self.frame_sync
    }
    pub fn data_dma(&self) -> bool {
        self.cr & 4 != 0 && self.dr.is_some()
    }
    pub fn control_dma(&self) -> bool {
        self.cr & 1024 != 0 && self.csr.is_some()
    }
    pub fn write(&mut self, off: u32, v: u32, lanes: u32) -> Result<(), &'static str> {
        match off {
            0 => {
                let mask = lanes
                    & match self.cr & 3 {
                        3 => 0x7c7,
                        1 => 0x7ff,
                        _ => 0x77fff,
                    };
                let cr = self.cr & !mask | v & mask;
                if cr & 3 == 2 || cr & 48 == 48 || cr >> 16 > 3 {
                    return Err("reserved SPDIFRX configuration");
                }
                if self.cr & 3 == 3 && cr & 3 == 1 {
                    return Err("SPDIFRX must be disabled before restarting sync");
                }
                if cr & 3 == 0 {
                    *self = Self {
                        imr: self.imr,
                        flags: self.flags & 63,
                        dr: self.dr,
                        csr: self.csr,
                        ..Default::default()
                    };
                }
                self.cr = cr;
            }
            4 => self.imr = (self.imr & !lanes | v & lanes) & 127,
            12 => self.flags &= !(v & lanes & 60),
            _ => {}
        }
        Ok(())
    }
    pub fn read(&mut self, off: u32) -> u32 {
        match off {
            0 => self.cr,
            4 => self.imr,
            8 => self.flags | ((self.width5() & 32767) << 16),
            16 => {
                let v = self.dr.take().unwrap_or_default();
                self.dr = self.buffered.take();
                if self.dr.is_none() {
                    self.flags &= !1;
                }
                v
            }
            20 => {
                self.flags &= !2;
                self.csr.take().unwrap_or_default()
            }
            24 => self.thresholds(),
            _ => 0,
        }
    }
    pub fn idle(&mut self, clocks: u32) {
        if self.cr & 3 == 0
            || self.flags & 0x1c0 != 0
            || !self.locked && self.cr & (1 << 14) != 0 && self.count == 0
        {
            return;
        }
        self.quiet = self.quiet.saturating_add(clocks);
        if self.quiet >= 8192 {
            self.flags |= 256;
        }
    }
    fn framing_error(&mut self) {
        if self.locked {
            self.flags |= 64;
        } else if self.retries == [0, 3, 15, 63][(self.cr >> 12 & 3) as usize] {
            self.flags |= 128;
        } else {
            self.retries += 1;
        }
        self.count = 0;
    }
    pub fn symbol(&mut self, input: u8, level: bool, clocks: u16) {
        if self.cr & 3 == 0 || u32::from(input) != self.cr >> 16 || self.flags & 0x1c0 != 0 {
            return;
        }
        if level != (self.history & 1 != 0) {
            self.quiet = 0;
        }
        self.idle(clocks.into());
        if self.flags & 256 != 0 {
            return;
        }
        self.history = self.history << 1 | u8::from(level);
        self.count += 1;
        if self.count < 8 {
            return;
        }
        if self.count == 8 {
            let preamble = match self.history {
                0xe8 | 0x17 => 1,
                0xe2 | 0x1d => 2,
                0xe4 | 0x1b => 3,
                _ if !self.locked => {
                    self.count = 7;
                    return;
                }
                _ => {
                    self.framing_error();
                    return;
                }
            };
            self.begin(preamble);
            return;
        }
        let change = matches!(self.history & 3, 1 | 2);
        if self.count & 1 != 0 {
            if !change {
                self.framing_error();
            }
            return;
        }
        self.bits |= u32::from(change) << (self.count / 2 - 5);
        if self.count == 64 {
            self.count = 0;
            self.ui = clocks.into();
            if !self.locked {
                self.locked = true;
                self.flags |= 32;
            } else {
                self.accept();
            }
        }
    }
    // Latch reception at B so a mid-payload enable waits for the next block.
    fn begin(&mut self, preamble: u8) {
        self.frame_sync = !self.frame_sync;
        if let Some(n) = self.block {
            let expected = match n {
                0 => 1,
                n if n % 2 == 0 => 2,
                _ => 3,
            };
            if preamble != expected {
                self.framing_error();
                return;
            }
        }
        self.preamble = preamble;
        self.bits = 0;
        if self.locked && preamble == 1 {
            self.flags |= 16;
            self.receiving = self.cr & 3 == 3;
            self.block = Some(0);
            self.control = 0;
        }
    }

    fn accept(&mut self) {
        let Some(n) = self.block else { return };
        self.block = Some((n + 1) % 384);
        self.control |= ((self.bits >> 25) & 1) << (n % 16);
        if u32::from(n & 1) == (self.cr >> 11 & 1) {
            self.control |= ((self.bits >> 26) & 1) << (16 + n % 16 / 2);
        }
        if n % 16 == 15 {
            self.csr = Some(self.control | (u32::from(n == 15) << 24));
            self.flags |= 2;
            self.control = 0;
        }
        let parity = self.bits.count_ones() & 1;
        self.flags |= parity << 2;
        if !self.receiving {
            return;
        }
        // RX_BUF must accept each subframe before packing (RM0433 Figs. 681–682).
        if std::mem::take(&mut self.skip) {
            return;
        }
        if self.buffered.is_some() {
            self.flags |= 8;
            self.skip = self.cr & 8 != 0;
            return;
        }
        let mut meta = (u32::from(self.preamble) << 4) | ((self.bits >> 23) & 14) | parity;
        for (bit, mask) in [(6, 1), (7, 2), (8, 12), (9, 48)] {
            if self.cr & (1 << bit) != 0 {
                meta &= !mask;
            }
        }
        let data = self.bits & 0xffffff;
        let value = match self.cr >> 4 & 3 {
            0 => data | meta << 24,
            1 => data << 8 | meta,
            _ => match self.packed.take() {
                None => {
                    self.packed = Some(data >> 8);
                    return;
                }
                Some(first) => (first << 16) | (data >> 8),
            },
        };
        if self.dr.is_none() {
            self.dr = Some(value);
            self.flags |= 1;
        } else {
            self.buffered = Some(value);
        }
    }
}
