use super::{Bus, V7mBus, ecb, power::Power, register};
use serde::{Deserialize, Serialize};

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Host {
    enabled: u32,
    rng: Entropy,
    dma: Dma,
    unmasked: u32,
    pending: u32,
    key: u32,
    locked: bool,
    lifecycle: Option<u32>,
    written: u8,
}
impl Host {
    pub fn valid(&self) -> bool {
        self.enabled <= 1
            && self.key <= 2
            && matches!(self.lifecycle, None | Some(0 | 2))
            && self.written <= 15
    }
    pub fn access(&mut self, o: u32, w: Option<u32>, ram: &mut [u8], power: &Power) -> Option<u32> {
        match (o, w) {
            (0x500, _) => register(&mut self.enabled, w, 1),
            _ if self.enabled == 0 => None,
            (0x1c2c, Some(n)) => {
                self.dma.transfer(n, ram, power)?;
                self.pending |= 3 << 6;
                Some(0)
            }
            (0x1400..=0x19ff | 0x1c00..=0x1dff, _) => self.dma.register(o - 0x1000, w),
            (0x1a00, None) => Some(self.pending),
            (0x1a04, _) => {
                if let Some(v) = w {
                    self.unmasked = !v & 0x1ffffff;
                }
                Some(!self.unmasked & 0x1ffffff)
            }
            (0x1a08, Some(v)) => {
                self.pending &= !v;
                Some(0)
            }
            (0x1100..=0x11ff, _) => self.rng.access(o, w),
            (0x1a38, _) => register(&mut self.key, w, 2),
            (0x1a4c, None | Some(0 | 1)) => {
                self.locked |= w == Some(1);
                Some(self.locked.into())
            }
            (0x1a50, None) => Some((self.written == 15).into()),
            // Only validity is observable. Keep key material out of snapshots.
            (0x1a50..=0x1a5c, Some(_)) if self.lifecycle.is_some() => {
                self.written |= 1 << ((o - 0x1a50) / 4);
                Some(0)
            }
            (0x1a60, Some(v @ (0 | 2))) => {
                self.lifecycle.get_or_insert(v);
                Some(0)
            }
            (0x1a60, None) => Some(self.lifecycle.map_or(2, |v| v | 256)),
            _ => None,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Entropy {
    clock: u32,
    source: u32,
    oscillator: u32,
    period: u32,
    mask: u32,
    status: u32,
    data: Option<[u32; 6]>,
}
impl Default for Entropy {
    fn default() -> Self {
        Self {
            clock: 0,
            source: 0,
            oscillator: 0,
            period: 65535,
            mask: 63,
            status: 0,
            data: None,
        }
    }
}
impl Entropy {
    fn access(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        match (o, w) {
            (0x1100, _) => register(&mut self.mask, w, 63),
            (0x1104, None) => Some(self.status),
            (0x1108, Some(v)) => {
                self.status &= !v;
                Some(0)
            }
            (0x110c, _) => register(&mut self.oscillator, w, 3),
            (0x1110, None) => Some(self.data.is_some().into()),
            (0x1114..=0x1128, None) => Some(self.data?[(o as usize - 0x1114) / 4]),
            (0x112c, _) => register(&mut self.source, w, 1),
            (0x1130, _) => register(&mut self.period, w, !0),
            (0x1140, Some(1)) => {
                *self = Self::default();
                Some(0)
            }
            (0x11b8, None) => Some(self.clock & self.source),
            (0x11c4, Some(_)) => register(&mut self.clock, w, 1),
            _ => None,
        }
    }
}
impl Host {
    pub fn irq(&self) -> bool {
        self.enabled != 0 && self.pending & self.unmasked != 0
    }
}
impl super::Bus {
    /// Active oscillator and sample interval in CPU clocks for the external noise source.
    pub fn cc310_sampling(&self) -> Option<(u32, u32)> {
        let r = &self.cc310.rng;
        (self.cc310.enabled & r.clock & r.source != 0).then_some((r.oscillator, r.period))
    }
    /// Inject a completed 192-bit entropy collection, low word first.
    pub fn supply_cc310_entropy(&mut self, words: [u32; 6]) -> bool {
        if self.cc310_sampling().is_none() {
            return false;
        }
        let h = &mut self.cc310;
        h.rng.data = Some(words);
        h.rng.status |= 1;
        if h.rng.mask & 1 == 0 {
            h.pending |= 1 << 10
        }
        true
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Dma {
    aes_clk: u32,
    dma_clk: u32,
    engine: u32,
    src: u32,
    dst: u32,
    size: u32,
    mode: u32,
    key: u128,
    written: u8,
    iv: u128,
}
impl Dma {
    fn register(&mut self, o: u32, w: Option<u32>) -> Option<u32> {
        match o {
            0x810 => register(&mut self.aes_clk, w, 1),
            0x820 => register(&mut self.dma_clk, w, 1),
            0x900 => register(&mut self.engine, w, 1),
            0x910 | 0xc20 | 0xd20 if w.is_none() => Some(0),
            0xc28 => {
                self.src = w?;
                Some(0)
            }
            0xd28 => {
                self.dst = w?;
                Some(0)
            }
            0xd2c => {
                self.size = w?;
                Some(0)
            }
            _ if self.aes_clk == 0 => None,
            0x470 if w.is_none() => Some(0),
            0x4c0 if matches!(w, None | Some(0 | 4)) => register(&mut self.mode, w, 4),
            0x400..=0x40c | 0x440..=0x44c => {
                let i = (o & 15) / 4;
                let word = if o < 0x440 {
                    w?;
                    self.written |= 1 << i;
                    &mut self.key
                } else {
                    &mut self.iv
                };
                let shift = i * 32;
                if let Some(v) = w {
                    *word = (*word & !(u128::from(u32::MAX) << shift)) | u128::from(v) << shift;
                }
                Some((*word >> shift) as u32)
            }
            _ => None,
        }
    }
    fn transfer(&mut self, n: u32, ram: &mut [u8], power: &Power) -> Option<()> {
        if self.dma_clk != 1 || n == 0 || n != self.size {
            return None;
        }
        let a = Bus::sram_offset(self.src, n)?;
        let b = Bus::sram_offset(self.dst, n)?;
        let len = n as usize;
        if !power.accessible(a, len) || !power.accessible(b, len) || (a != b && a.abs_diff(b) < len)
        {
            return None;
        }
        match self.engine {
            0 => ram.copy_within(a..a + len, b),
            1 if self.aes_clk == 1
                && self.written == 15
                && n.is_multiple_of(16)
                && matches!(self.mode, 0 | 4) =>
            {
                for i in (0..len).step_by(16) {
                    let input = u128::from_be_bytes(ram[a + i..a + i + 16].try_into().ok()?);
                    let chain = if self.mode == 4 { self.iv } else { 0 };
                    let output =
                        ecb::encrypt(self.key.to_be_bytes(), (input ^ chain).to_be_bytes());
                    if self.mode == 4 {
                        self.iv = u128::from_be_bytes(output);
                    }
                    ram[b + i..b + i + 16].copy_from_slice(&output);
                }
            }
            _ => return None,
        }
        self.size = 0;
        Some(())
    }
}
