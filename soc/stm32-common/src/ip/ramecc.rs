//! RM0433 §3.4. Errors come from explicit reports only.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug)]
pub enum RamError {
    Single,
    Double,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
struct Monitor {
    cr: u32,
    sr: u32,
    far: u32,
    data: [u32; 2],
}

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct Ramecc {
    ier: u32,
    monitors: [Monitor; 5],
}

impl Ramecc {
    pub fn implemented(offset: u32, count: usize) -> bool {
        offset == 0
            || (1..=count).contains(&((offset / 32) as usize))
                && matches!(offset % 32, 0 | 4 | 8 | 12 | 16 | 20)
    }
    pub fn read(&self, offset: u32) -> u32 {
        if offset == 0 {
            return self.ier;
        }
        let m = &self.monitors[(offset / 32 - 1) as usize];
        match offset % 32 {
            0 => m.cr,
            4 => m.sr,
            8 => m.far,
            12 => m.data[0],
            16 => m.data[1],
            _ => 0, // MxFECR: no synthetic ECC check bits.
        }
    }
    pub fn write(&mut self, offset: u32, value: u32) {
        if offset == 0 {
            self.ier = value & 15;
            return;
        }
        let m = &mut self.monitors[(offset / 32 - 1) as usize];
        match offset % 32 {
            0 => m.cr = value & 0x3c,
            4 => m.sr &= value, // MxSR flags clear on zero.
            _ => {}
        }
    }
    pub fn report(&mut self, index: usize, word: u32, data: [u32; 2], error: RamError) {
        let m = &mut self.monitors[index];
        // MxCR.ECCELEN controls capture, independently of IRQ enables.
        if m.cr & 32 != 0 && m.sr == 0 {
            m.far = word;
            m.data = data;
        }
        m.sr |= match error {
            RamError::Single => 1,
            RamError::Double => 2,
        };
    }
    pub fn irq(&self) -> bool {
        // §3.4.1 GIE gates only the global selections.
        let global = if self.ier & 1 != 0 { self.ier >> 1 } else { 0 };
        self.monitors
            .iter()
            .any(|m| m.sr & (global | m.cr >> 2) != 0)
    }
    pub fn valid(&self, count: usize) -> bool {
        self.ier <= 15
            && self.monitors.iter().enumerate().all(|(i, m)| {
                m.cr & !60 == 0
                    && m.sr <= 7
                    && (i < count || (m.cr | m.sr | m.far | m.data[0] | m.data[1]) == 0)
            })
    }
}
