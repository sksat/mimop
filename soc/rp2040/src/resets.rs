//! RP2040 subsystem resets (datasheet §2.14).
//!
//! Peripheral register access while reset is asserted is not gated yet.

use crate::bus::WriteKind;

const RESET_MASK: u32 = 0x01ff_ffff;

#[derive(Debug, Clone, Copy)]
pub struct Resets {
    reset: u32,
    wdsel: u32,
}

impl Default for Resets {
    fn default() -> Self {
        Self {
            reset: RESET_MASK,
            wdsel: 0,
        }
    }
}

impl Resets {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn contains(address: u32) -> bool {
        (0x4000_c000..0x4000_d000).contains(&address)
    }

    pub fn read(&self, offset: u32) -> u32 {
        match offset {
            0 => self.reset,
            4 => self.wdsel,
            8 => !self.reset & RESET_MASK, // §2.14: reset release completes immediately.
            _ => 0,
        }
    }

    pub fn write(&mut self, offset: u32, value: u32, kind: WriteKind) {
        let reg = match offset {
            0 => &mut self.reset,
            4 => &mut self.wdsel,
            _ => return,
        };
        *reg = kind.apply(*reg, value) & RESET_MASK;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::WriteKind;

    #[test]
    fn reset_values_and_done() {
        let mut resets = Resets::new();
        assert_eq!(resets.read(0), 0x01ff_ffff);
        assert_eq!(resets.read(4), 0);
        assert_eq!(resets.read(8), 0);
        resets.write(0, 1 << 5, WriteKind::Clr);
        assert_eq!(resets.read(8), 1 << 5);
        resets.write(0, 0, WriteKind::Normal);
        assert_eq!(resets.read(8), 0x01ff_ffff);
        resets.write(8, 0, WriteKind::Normal);
        assert_eq!(resets.read(8), 0x01ff_ffff);
    }

    #[test]
    fn aliases_and_mask() {
        let mut resets = Resets::new();
        resets.write(4, u32::MAX, WriteKind::Set);
        assert_eq!(resets.read(4), 0x01ff_ffff);
        resets.write(4, 3, WriteKind::Xor);
        assert_eq!(resets.read(4), 0x01ff_fffc);
        resets.write(4, 4, WriteKind::Clr);
        assert_eq!(resets.read(4) & 7, 0);
    }
}
