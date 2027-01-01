//! RP2040 system configuration registers.

use crate::bus::WriteKind;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Syscfg {
    registers: [u32; 8],
}

impl Default for Syscfg {
    fn default() -> Self {
        Self {
            registers: [0, 0, 0x1000_0000, 0, 0, 0x66, 0, 0],
        }
    }
}

impl Syscfg {
    pub fn contains(addr: u32) -> bool {
        (0x4000_4000..0x4000_8000).contains(&addr)
    }

    pub(crate) fn fifo_nmi(&self) -> bool {
        (self.registers[0] | self.registers[1]) & (3 << 15) != 0
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn read(&self, addr: u32) -> u32 {
        self.registers
            .get(((addr & 0xfff) / 4) as usize)
            .copied()
            .unwrap_or(0)
    }

    pub fn write(&mut self, addr: u32, value: u32, kind: WriteKind) {
        let offset = addr & 0xfff;
        if offset < 0x20 {
            let index = (offset / 4) as usize;
            self.registers[index] = kind.apply(self.registers[index], value);
        }
    }
}
