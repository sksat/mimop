//! RP2350 PSM register block.

use essiun_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x4001_8000;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Psm {
    regs: [u32; 3],
    pub forced_off: bool,
}

impl Psm {
    pub fn read(&self, off: u32) -> u32 {
        match off {
            0..=8 => self.regs[(off / 4) as usize],
            0xc => 0x01ff_ffff,
            _ => 0,
        }
    }

    pub fn write(&mut self, off: u32, val: u32, kind: WriteKind) {
        if off <= 8 {
            let r = &mut self.regs[(off / 4) as usize];
            *r = kind.apply(*r, val) & 0x01ff_ffff;
            if off == 4 && *r != 0 {
                self.forced_off = true;
            }
        }
    }
}
