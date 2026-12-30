//! Target-local ARMv7-M debug fabric. Only CPU-visible SCS state belongs in snapshots.
use super::Stm32h743System;
mod rom;
use mimop_core::arm::core_debug::*;
use mimop_cortex_m::debug::Ap;
pub use mimop_stm32_mainline::bmp::{listen, listen_limited, run_bmp_server};
use rom::{alias, component, view};
pub type Target = mimop_stm32_mainline::bmp::Target<Stm32h743System>;
mimop_stm32_mainline::impl_bmp_machine! { [] Stm32h743System,7,0x450,
 fn mapped(&mut self,ap:u8,a:u32)->Option<u32>{self.debug_ap_word(ap,a)}
 fn view(ap:u8,a:u32)->(u8,u32){view(ap,a)}
 fn alias(a:u32)->Option<u32>{alias(a)}
 fn run(&mut self,end:mimop_core::time::Tick){self.run_until_clock_change(end)}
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
const FP_COMP_LAST: u32 = FP_COMP_BASE + 28;
const FP_CTRL_FIXED: u32 = 0x10000080;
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
