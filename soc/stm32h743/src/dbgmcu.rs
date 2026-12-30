//! Debug freeze selections apply while virtual time advances under halting debug.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default, Clone)]
pub struct Dbgmcu([u32; 5]);
impl Dbgmcu {
    fn slot(offset: u32) -> Option<(usize, u32)> {
        Some(match offset {
            4 => (0, 0x1070_01bf),
            0x34 => (1, 1 << 6),
            0x3c => (2, 0xe003ff),
            0x4c => (3, 0x2007_0003),
            0x54 => (4, 0x51e80),
            _ => return None,
        })
    }

    pub fn read(&self, offset: u32) -> Option<u32> {
        if offset == 0 {
            Some(0x2003_6450)
        } else {
            Some(self.0[Self::slot(offset)?.0])
        }
    }

    pub(crate) fn write(&mut self, offset: u32, value: u32, lanes: u32) {
        if let Some((i, m)) = Self::slot(offset) {
            self.0[i] = mimop_stm32_common::ip::merge(self.0[i], value, lanes, m)
        }
    }
}
