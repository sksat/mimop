//! Alternate function remapping (RM0008 Rev 21 §9.3–9.4).
use crate::{
    gpio::{PinDrive, PortId},
    merge,
};
pub mod reg {
    pub const EVCR: u32 = 0;
    pub const MAPR: u32 = 4;
    pub const EXTICR1: u32 = 8;
    pub const EXTICR2: u32 = 12;
    pub const EXTICR3: u32 = 16;
    pub const EXTICR4: u32 = 20;
    pub const MAPR2: u32 = 28;
}
use reg::*;
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Afio {
    regs: [u32; 8],
    swj: u8,
}

impl Afio {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn writable_mask(offset: u32) -> u32 {
        match offset {
            EVCR => 0xff,
            MAPR => 0x071f_ffff,
            EXTICR1 | EXTICR2 | EXTICR3 | EXTICR4 => 0xffff,
            _ => 0,
        }
    }
    /// Undefined SWJ_CFG readback is fixed at zero. A full MAPR RMW thus restores full SWJ.
    pub fn read(&self, offset: u32) -> u32 {
        self.regs.get((offset / 4) as usize).copied().unwrap_or(0)
    }
    pub fn write(&mut self, offset: u32, value: u32, lanes: u32) -> Option<&'static str> {
        let mut old = self.read(offset);
        if offset == MAPR {
            old |= u32::from(self.swj) << 24;
        }
        let mut n = merge(old, value, lanes, Self::writable_mask(offset));
        if offset == MAPR {
            if n >> 6 & 3 == 2 || n >> 10 & 3 == 1 {
                return Some("unsupported: AFIO reserved TIM remap");
            }
            if n >> 4 & 3 == 2 {
                return Some("AFIO: reserved USART3_REMAP");
            }
            if lanes & 0x0700_0000 != 0 {
                let mode = (n >> 24) as u8;
                match mode {
                    0 | 1 | 2 | 4 => self.swj = mode,
                    // MAPR.SWJ_CFG is write-only. Embassy uses 111 (SwjCfg::NO_OP)
                    // to change remaps without restoring JTAG on occupied pads.
                    7 => {}
                    _ => return Some("unsupported: AFIO reserved SWJ_CFG"),
                }
            }
            n &= 0x00ff_ffff;
        }
        if let Some(r) = self.regs.get_mut((offset / 4) as usize) {
            *r = n;
        }
        None
    }
    pub fn swj_cfg(&self) -> u8 {
        self.swj
    }
    pub fn exti_codes(&self) -> [u8; 16] {
        std::array::from_fn(|i| ((self.regs[2 + i / 4] >> (4 * (i % 4))) & 15) as u8)
    }
    /// SWJ owns the pad independently of the GPIO registers (§9.1.1, §9.3.5 Table 36).
    pub fn debug_drive(&self, port: PortId, pin: usize) -> Option<PinDrive> {
        use PinDrive::*;
        use PortId::*;
        match (port, pin) {
            (A, 13) if self.swj != 4 => Some(PullUp),
            (A, 14) if self.swj != 4 => Some(PullDown),
            (A, 15) if self.swj <= 1 => Some(PullUp),
            (B, 3) if self.swj <= 1 => Some(Undriven),
            (B, 4) if self.swj == 0 => Some(PullUp),
            _ => None,
        }
    }
}
