//! RM0351 Rev 9 EXTI and SYSCFG_EXTICR. Serial wake lines bypass the GPIO edge latches.
use mimop_stm32_common::ip::merge;
pub mod reg {
    pub const IMR1: u32 = 0;
    pub const EMR1: u32 = 4;
    pub const RTSR1: u32 = 8;
    pub const FTSR1: u32 = 12;
    pub const SWIER1: u32 = 16;
    pub const PR1: u32 = 20;
    pub const IMR2: u32 = 32;
    pub const EMR2: u32 = 36;
    pub const RTSR2: u32 = 40;
    pub const FTSR2: u32 = 44;
    pub const SWIER2: u32 = 48;
    pub const PR2: u32 = 52;
    pub const MEMRMP: u32 = 0;
    pub const CFGR1: u32 = 4;
    pub const EXTICR1: u32 = 8;
    pub const EXTICR4: u32 = 20;
}
use reg::*;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Exti {
    regs: [u32; 14],
    previous: u16,
    event: bool,
}
impl Default for Exti {
    fn default() -> Self {
        let mut regs = [0; 14];
        regs[IMR1 as usize / 4] = 0xff82_0000;
        regs[IMR2 as usize / 4] = 0xffff_ff87;
        Self {
            regs,
            previous: 0,
            event: false,
        }
    }
}
impl Exti {
    fn word(&mut self, off: u32) -> &mut u32 {
        &mut self.regs[off as usize / 4]
    }
    pub fn read(&self, off: u32) -> u32 {
        self.regs.get((off / 4) as usize).copied().unwrap_or(0)
    }
    fn mask(i: u32) -> u32 {
        match i {
            IMR1 | EMR1 => !0,
            RTSR1..=PR1 => 0x7dffff,
            IMR2 | EMR2 => 255,
            RTSR2..=PR2 => 0x78,
            _ => 0,
        }
    }
    pub(crate) fn valid(&self, levels: u16) -> bool {
        self.previous == levels
            && self
                .regs
                .iter()
                .enumerate()
                .all(|(i, v)| (v ^ Self::default().regs[i]) & !Self::mask(i as u32 * 4) == 0)
    }
    pub fn write(&mut self, off: u32, value: u32, lanes: u32) {
        let off = off & !3;
        let mask = Self::mask(off);
        if mask == 0 {
            return;
        }
        let bits = value & lanes & mask;
        match off {
            SWIER1 | SWIER2 => {
                let rising = bits & !self.read(off);
                *self.word(off) |= bits;
                // RM0351 EXTI qualifies the request at the edge, independently of EMR.
                let imr = if off == SWIER1 { IMR1 } else { IMR2 };
                *self.word(off + 4) |= rising & self.read(imr);
                if off == SWIER1 {
                    self.event |= rising & self.read(EMR1) & 65535 != 0;
                }
            }
            PR1 | PR2 => {
                *self.word(off) &= !bits;
                *self.word(off - 4) &= !bits;
            }
            _ => *self.word(off) = merge(self.read(off), value, lanes, mask),
        }
    }
    /// Edges of the configurable lines that do not come from a pad.
    pub(crate) fn internal(&mut self, old: u32, new: u32) {
        let edges = (!old & new & self.read(RTSR1)) | (old & !new & self.read(FTSR1));
        *self.word(PR1) |= edges;
        self.event |= edges & self.read(EMR1) != 0;
    }
    pub(crate) fn dac_line(&self) -> bool {
        self.previous & 512 != 0
    }
    pub(crate) fn adc_lines(&self) -> [bool; 2] {
        [11, 15].map(|i| self.previous & (1 << i) != 0)
    }
    pub(crate) fn sample(&mut self, levels: u16, rebase: bool) {
        if !rebase {
            let edges = u32::from(!self.previous & levels) & self.read(RTSR1)
                | u32::from(self.previous & !levels) & self.read(FTSR1);
            *self.word(PR1) |= edges;
            self.event |= edges & self.read(EMR1) != 0;
        }
        self.previous = levels;
    }
    pub fn take_event(&mut self) -> bool {
        std::mem::take(&mut self.event)
    }
    pub fn irq_level(&self, irq: usize) -> bool {
        let group = match irq {
            1 => 1 << 16,
            2 => 1 << 19,
            3 => 1 << 20,
            41 => 1 << 18,
            64 => 3 << 21,
            6..=10 => 1 << (irq - 6),
            23 => 0x3e0,
            40 => 0xfc00,
            _ => 0,
        };
        self.read(IMR1) & self.read(PR1) & group != 0
    }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Syscfg(pub [u32; 14]);
impl Default for Syscfg {
    fn default() -> Self {
        Self([0, 0x7c00_0001, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 32])
    }
}
impl Syscfg {
    const MASK: [u32; 14] = [
        0x107, 0xfc7f0101, 0x7777, 0x7777, 0x7777, 0x7777, 1, 0x10f, !0, 255, 0, 0, 6, 63,
    ];
    pub fn valid(&self) -> bool {
        self.0.iter().zip(Self::MASK).all(|(v, m)| v & !m == 0)
    }
    pub fn read(&self, off: u32) -> u32 {
        self.0[off as usize / 4]
    }
    pub(crate) fn parity_error(&mut self) {
        self.0[7] |= 1 << 8;
    }
    pub fn write(&mut self, off: u32, v: u32, lanes: u32) {
        let i = off as usize / 4;
        // RM0351 SYSCFG permits software to clear FWDIS only.
        const FWDIS: u32 = 1;
        if off == 0x1c {
            self.0[i] |= v & lanes & 15;
            self.0[i] &= !(v & lanes & 0x100);
            return;
        }
        let mut mask = Self::MASK[i];
        if off == CFGR1 {
            mask &= !FWDIS | self.0[i];
        }
        self.0[i] = merge(self.0[i], v, lanes, mask);
    }
    pub fn levels(&self, ports: [u16; 8]) -> u16 {
        let mut levels = 0;
        for line in 0..16 {
            let port = self.0[EXTICR1 as usize / 4 + line / 4] >> (4 * (line % 4)) & 7;
            levels |= ports[port as usize] & (1 << line);
        }
        levels
    }
}
