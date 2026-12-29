use super::{block::PioBlockV1, execute::PioFifo, v1::Extension};
use crate::write_kind::WriteKind;

impl PioBlockV1 {
    pub fn gpiobase(&self) -> u8 {
        self.ext.gpiobase
    }
}

fn storage(offset: u32) -> Option<(usize, usize)> {
    if !(0x128..0x168).contains(&offset) || !offset.is_multiple_of(4) {
        return None;
    }
    let word = ((offset - 0x128) / 4) as usize;
    Some((word / 4, word % 4))
}

impl Extension {
    pub(super) fn read_window(&self, fifo: &[PioFifo; 4], offset: u32) -> Option<u32> {
        if offset == 0x168 {
            return Some(self.gpiobase.into());
        }
        let (i, j) = storage(offset)?;
        let mode = self.sm[i];
        Some(if mode.put && !mode.get {
            fifo[i].rx[j]
        } else {
            0
        })
    }
    pub(super) fn write_window(
        &mut self,
        fifo: &mut [PioFifo; 4],
        offset: u32,
        value: u32,
        kind: WriteKind,
    ) {
        if offset == 0x168 {
            self.gpiobase = (kind.apply(self.gpiobase.into(), value) & 16) as u8;
        } else if let Some((i, j)) = storage(offset)
            && self.sm[i].get
            && !self.sm[i].put
        {
            fifo[i].rx[j] = kind.apply(fifo[i].rx[j], value);
        }
    }
}
