//! RM0433 §22. Bank 1 starts selected, but the controller starts disabled.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Fmc([u32; 24]);

const RESET: [u32; 24] = [
    0x30db, 0xfffffff, 0x30d2, 0xfffffff, 0x30d2, 0xfffffff, 0x30d2, 0xfffffff, 0x18, 0x40,
    0xfcfcfcfc, 0xfcfcfcfc, 0, 0xfffffff, 0xfffffff, 0xfffffff, 0xfffffff, 0x2d0, 0x2d0, 0xfffffff,
    0xfffffff, 0, 0, 0,
];
impl Default for Fmc {
    fn default() -> Self {
        Self(RESET)
    }
}
impl Fmc {
    fn index(offset: u32) -> Option<usize> {
        Some(match offset {
            0..=0x1c => offset / 4,
            0x80..=0x8c => 8 + (offset - 0x80) / 4,
            0x94 => 12,
            0x104 | 0x10c | 0x114 | 0x11c => 13 + (offset - 0x104) / 8,
            0x140..=0x158 => 17 + (offset - 0x140) / 4,
            _ => return None,
        } as usize)
    }
    pub fn read(&self, offset: u32) -> Option<u32> {
        Some(self.0[Self::index(offset)?])
    }
    pub(super) fn write(&mut self, offset: u32, v: u32, lanes: u32) -> Result<(), &'static str> {
        let i = Self::index(offset).unwrap();
        let mask = match i {
            0 => 0x833ffb7f,
            2 | 4 | 6 => 0x003ffb7f,
            1 | 3 | 5 | 7 => 0x3fffffff,
            8 => 0xffe76,
            9 => 0x3f,
            10 | 11 => u32::MAX,
            13..=16 => 0x300fffff,
            17 | 18 | 22 => 0x7fff,
            19 | 20 => 0xfffffff,
            21 => 0x7fffff,
            _ => 0,
        };
        let old = self.0[i];
        let new = mimop_stm32_common::ip::merge(old, v, lanes, mask);
        if matches!(i, 0 | 2 | 4 | 6) && new & !old & 1 != 0
            || i == 0 && new >> 31 != 0
            || i == 8 && new & 4 != 0
            || i == 21 && new & 7 != 0
        {
            return Err("FMC external memory enable or command");
        }
        self.0[i] = new;
        Ok(())
    }
}
