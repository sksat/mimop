//! RP2350 BOOTRAM, including write-once registers and BOOTLOCK claims.

use essiun_rp_common::write_kind::WriteKind;

pub const BASE: u32 = 0x400e_0000;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Bootram {
    #[serde(with = "essiun_core::state::array")]
    ram: [u32; 256],
    write_once: [u32; 2],
    bootlock_claimed: u8,
}

impl Default for Bootram {
    fn default() -> Self {
        Self {
            ram: [0; 256],
            write_once: [0; 2],
            bootlock_claimed: 0,
        }
    }
}

impl Bootram {
    pub fn reset_registers_keep_ram(&mut self) {
        self.write_once = [0; 2];
        self.bootlock_claimed = 0;
    }
    pub fn read(&self, off: u32) -> u32 {
        match off {
            0..=0x3ff => self.ram[(off / 4) as usize],
            0x800 | 0x804 => self.write_once[((off - 0x800) / 4) as usize],
            0x808 => u32::from(!self.bootlock_claimed),
            _ => 0,
        }
    }

    pub fn read_mut(&mut self, off: u32) -> u32 {
        if (0x80c..=0x828).contains(&off) && off.is_multiple_of(4) {
            let bit: u8 = 1 << ((off - 0x80c) / 4);
            if self.bootlock_claimed & bit == 0 {
                self.bootlock_claimed |= bit;
                return u32::from(bit);
            }
            return 0;
        }
        self.read(off)
    }

    pub fn write(&mut self, off: u32, val: u32, kind: WriteKind) {
        match off {
            0..=0x3ff => {
                let r = &mut self.ram[(off / 4) as usize];
                *r = kind.apply(*r, val);
            }
            0x800 | 0x804 => {
                let r = &mut self.write_once[((off - 0x800) / 4) as usize];
                *r |= kind.apply(*r, val);
            }
            // Table 447: BOOTLOCK_STAT is RW, 1 = unclaimed.
            0x808 => {
                let stat = kind.apply(u32::from(!self.bootlock_claimed), val);
                self.bootlock_claimed = !(stat as u8);
            }
            0x80c..=0x828 => self.bootlock_claimed &= !(1 << ((off - 0x80c) / 4)),
            _ => {}
        }
    }
}
