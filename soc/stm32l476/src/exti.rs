//! RM0351 Rev 9 EXTI and SYSCFG_EXTICR. Only GPIO lines reach the core.
use essiun_st_ip::merge;
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Exti {
    regs: [u32; 14],
    previous: u16,
    event: bool,
}
impl Default for Exti {
    fn default() -> Self {
        let mut regs = [0; 14];
        regs[0] = 0xff82_0000;
        regs[8] = 0xffff_ff87;
        Self {
            regs,
            previous: 0,
            event: false,
        }
    }
}
impl Exti {
    pub fn read(&self, off: u32) -> u32 {
        self.regs.get((off / 4) as usize).copied().unwrap_or(0)
    }
    fn mask(i: usize) -> u32 {
        match i {
            0 | 1 => !0,
            2..=5 => 0x7dffff,
            8 | 9 => 255,
            10..=13 => 0x78,
            _ => 0,
        }
    }
    pub(crate) fn valid(&self, levels: u16) -> bool {
        self.previous == levels
            && self
                .regs
                .iter()
                .enumerate()
                .all(|(i, v)| (v ^ Self::default().regs[i]) & !Self::mask(i) == 0)
            && self.regs[4] & !self.regs[5] == 0
            && self.regs[12] & !self.regs[13] == 0
    }
    pub fn write(&mut self, off: u32, value: u32, lanes: u32) {
        let i = off as usize / 4;
        let mask = Self::mask(i);
        if mask == 0 {
            return;
        }
        let bits = value & lanes & mask;
        match i {
            4 | 12 => {
                let rising = bits & !self.regs[i];
                self.regs[i] |= bits;
                self.regs[i + 1] |= rising;
                if i == 4 {
                    self.event |= rising & self.regs[1] & 65535 != 0;
                }
            }
            5 | 13 => {
                self.regs[i] &= !bits;
                self.regs[i - 1] &= !bits;
            }
            _ => self.regs[i] = merge(self.regs[i], value, lanes, mask),
        }
    }
    pub(crate) fn sample(&mut self, levels: u16, rebase: bool) {
        if !rebase {
            let edges = u32::from(!self.previous & levels) & self.regs[2]
                | u32::from(self.previous & !levels) & self.regs[3];
            self.regs[5] |= edges;
            self.event |= edges & self.regs[1] != 0;
        }
        self.previous = levels;
    }
    pub fn take_event(&mut self) -> bool {
        std::mem::take(&mut self.event)
    }
    pub fn irq_level(&self, irq: usize) -> bool {
        let group = match irq {
            6..=10 => 1 << (irq - 6),
            23 => 0x3e0,
            40 => 0xfc00,
            _ => 0,
        };
        self.regs[0] & self.regs[5] & group != 0
    }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct Syscfg(pub [u32; 10]);
impl Default for Syscfg {
    fn default() -> Self {
        Self([0, 0x7c00_0001, 0, 0, 0, 0, 0, 0, 0, 0])
    }
}
impl Syscfg {
    const MASK: [u32; 10] = [
        0x10f, 0xfc7f0101, 0x7777, 0x7777, 0x7777, 0x7777, 3, 0x10f, !0, 255,
    ];
    pub fn valid(&self) -> bool {
        self.0.iter().zip(Self::MASK).all(|(v, m)| v & !m == 0)
    }
    pub fn write(&mut self, i: usize, v: u32, lanes: u32) {
        self.0[i] = merge(self.0[i], v, lanes, Self::MASK[i]);
    }
    pub fn levels(&self, ports: [u16; 8]) -> u16 {
        let mut levels = 0;
        for line in 0..16 {
            let port = self.0[2 + line / 4] >> (4 * (line % 4)) & 7;
            levels |= ports[port as usize] & (1 << line);
        }
        levels
    }
}
