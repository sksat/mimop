//! Target-local ARMv7-M debug fabric. Only CPU-visible SCS state belongs in snapshots.
use super::Stm32h743System;
mod rom;
use rom::{alias, component, view};
mimop_stm32_mainline::stm32_bmp_target! { Stm32h743System,
    const DPIDR: u32 = 0x6ba02477;
    // Synthetic TARGETID using ST's JEP106 code and DBGMCU device 0x450. Revision unverified.
    const TARGETID: u32 = 0x04500041;
    fn ap(i: u8) -> Option<Ap> {
        // D3 reuses the system view without modelling domain isolation or a separate ROM.
        let (idr, base) = match i {
            0 | 1 => (0x8477_0001, rom::MCU | 3),
            2 => (0x5477_0002, rom::APB | 3),
            _ => return None,
        };
        Some(Ap { idr, base, cfg: 0 })
    }
}
impl Stm32h743System {
    pub(super) fn debug_read_word(&mut self, a: u32) -> Option<u32> {
        let (ap, a) = view(0, a);
        self.debug_ap_word(ap, a)
    }
    fn debug_ap_word(&mut self, ap: u8, a: u32) -> Option<u32> {
        if let Some(v) = component(ap, a) {
            return Some(v);
        }
        if ap == 2 {
            return self.cpu_read32(alias(a)?).ok();
        }
        match a {
            FP_CTRL_ADDR => Some(FP_CTRL_FIXED),
            FP_REMAP_ADDR | FP_COMP_BASE..=FP_COMP_LAST => Some(0),
            _ => self.debug_read_mapped_word(a),
        }
    }
}
