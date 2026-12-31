//! RM0008 §5.4. VDD stays above every PVD threshold (PVDO=0).
use crate::merge;

pub mod reg {
    pub const CR: u32 = 0;
    pub const CSR: u32 = 4;
}

#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Pwr {
    cr: u32,
    csr: u32,
}

impl Pwr {
    pub(crate) fn wake(&mut self) {
        self.csr |= 1;
    }
    pub(crate) fn standby_reset(&mut self, old: &Self) {
        self.csr = 2 | (old.csr & 1);
    }
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            reg::CR => 0x1ff,
            reg::CSR => 1 << 8,
            _ => 0,
        }
    }

    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            reg::CR => self.cr,
            reg::CSR => self.csr,
            _ => 0,
        }
    }

    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        let mask = Self::writable_mask(offset);
        match offset {
            reg::CR => {
                // CWUF and CSBF are write-one commands, two bits above WUF and SBF.
                const CLEAR: u32 = (1 << 2) | (1 << 3);
                self.csr &= !((value & lanes & CLEAR) >> 2);
                self.cr = merge(self.cr, value, lanes, mask & !CLEAR);
            }
            reg::CSR => self.csr = merge(self.csr, value, lanes, mask),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_and_standby_clear_commands_are_independent() {
        let mut pwr = Pwr { cr: 0, csr: 0x103 };
        pwr.write(reg::CR, 0x10c, 0xff00);
        assert_eq!(pwr.read(reg::CSR), 0x103);
        pwr.write(reg::CR, 4, 0xff);
        assert_eq!(pwr.read(reg::CSR), 0x102);
        pwr.write(reg::CR, 8, 0xff);
        assert_eq!(pwr.read(reg::CSR), 0x100);
        assert_eq!(pwr.read(reg::CR), 0x100);
    }
}
