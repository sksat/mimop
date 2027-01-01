use super::*;
impl<C: F4Chip> Stm32f4Bus<C> {
    #[inline]
    pub(super) fn can_deadline(&self) -> Option<Tick> {
        if C::NAME == "Stm32f446" {
            self.can.due()
        } else {
            None
        }
    }
    pub(crate) fn can_connector(&mut self) -> &mut dyn mimop::can::CanHost {
        self.schedule_can();
        &mut *self.can
    }
    pub(super) fn can_changed(&mut self) {
        self.refresh_auxiliary(IRQ_USB);
    }
    pub(super) fn schedule_can(&mut self) {
        if C::NAME != "Stm32f446" {
            return;
        }
        use crate::gpio::reg::{AFRH, AFRL, MODER};
        use crate::rcc::reg::{APB1ENR, APB1RSTR};
        let pair = |p: usize, i: u32| {
            let g = &self.gpio[p];
            g.config(MODER) >> (2 * i) & 15 == 10
                && g.config(if i < 8 { AFRL } else { AFRH }) >> (4 * (i % 8)) & 255 == 0x99
        };
        let pins = u32::from(pair(0, 11) || pair(1, 8));
        let pins = pins | u32::from(pair(1, 5) || pair(1, 12)) << 1;
        let stop = self.dbg.read(crate::dbgmcu::reg::APB1FZ) >> 25;
        self.can.clock(
            self.now.0,
            self.rcc.read(APB1ENR) >> 25,
            self.rcc.read(APB1RSTR) >> 25,
            (self.rcc.clocks().apb1_div).into(),
            pins,
            stop,
            self.debug_hold,
        );
        self.can_changed();
    }
    pub(super) fn can_access(&mut self, o: u32, w: Option<u32>) -> u32 {
        self.schedule_can();
        let result = self.can.access((o / 1024) as usize, o % 1024, w);
        self.can_changed();
        result.unwrap_or_else(|e| {
            self.attention
                .set_unsupported(format!("{e} at CAN offset {o:#x}"));
            0
        })
    }
}

// Preserve the F411 payload, whose device map has no CAN cells.
use mimop_stm32_common::ip::bxcan::BxCan;
use serde::{Deserialize, Serialize};
pub(super) fn save<C: F4Chip, S: serde::Serializer>(can: &BxCan, s: S) -> Result<S::Ok, S::Error> {
    if C::NAME == "Stm32f446" {
        can.serialize(s)
    } else {
        ().serialize(s)
    }
}
pub(super) fn load<'de, C: F4Chip, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Box<BxCan>, D::Error> {
    if C::NAME == "Stm32f446" {
        Box::deserialize(d)
    } else {
        <()>::deserialize(d)?;
        Ok(Box::new(BxCan::new(0)))
    }
}
