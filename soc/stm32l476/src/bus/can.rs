use super::*;
impl Stm32l476Bus {
    pub(crate) fn can_connector(&mut self) -> &mut dyn mimop::can::CanHost {
        self.schedule_can();
        &mut *self.can
    }
    pub(super) fn can_changed(&mut self) {
        self.dirty.usb = true;
        self.deadline.set(None);
    }
    pub(super) fn schedule_can(&mut self) {
        use crate::gpio::reg::{AFRH, AFRL, MODER};
        use crate::rcc::reg::{APB1ENR1, APB1RSTR1};
        let pair = |p: usize, i: u32| {
            let g = &self.gpio[p];
            g.config(MODER) >> (2 * i) & 15 == 10
                && g.config(if i < 8 { AFRL } else { AFRH }) >> (4 * (i % 8)) & 255 == 0x99
        };
        let pins = u32::from(pair(0, 11) || pair(1, 8));
        let stop = self.dbg[1] >> 25;
        self.can.clock(
            self.now.0,
            self.rcc.read(APB1ENR1) >> 25,
            self.rcc.read(APB1RSTR1) >> 25,
            (self.rcc.hclk_hz() / self.rcc.pclk1_hz().max(1)).into(),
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
