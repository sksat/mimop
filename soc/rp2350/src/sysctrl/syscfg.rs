//! RP2350 SYSCFG register block.

use mimop_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x4000_8000;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Syscfg {
    pub(crate) memory: mimop_rp_common::syscfg::Retention,
    pub(crate) inputs: mimop_rp_common::syscfg::Synchronizer,
    regs: [u32; 6],
}

impl Default for Syscfg {
    fn default() -> Self {
        Self {
            memory: Default::default(),
            inputs: Default::default(),
            regs: [0, 0, 0, 6, 0, 0],
        }
    }
}

impl Syscfg {
    pub fn read(&self, off: u32) -> u32 {
        self.regs.get((off / 4) as usize).copied().unwrap_or(0)
    }

    pub fn write(&mut self, off: u32, val: u32, kind: WriteKind) {
        if off <= 0x14 {
            let mask = [0, u32::MAX, 0xff00_ffff, 0xe, 0x1fff, 0xff][(off / 4) as usize];
            let r = &mut self.regs[(off / 4) as usize];
            *r = (*r & !mask) | (kind.apply(*r, val) & mask);
        }
    }
}
