use super::*;
impl Stm32f103Bus {
    pub(crate) fn can_connector(&mut self) -> &mut dyn mimop::can::CanHost {
        self.schedule_can();
        &mut *self.can
    }
    pub(super) fn can_changed(&mut self) {
        self.dirty_lines |= USB;
        self.events_dirty.set(true);
    }
    pub(super) fn schedule_can(&mut self) {
        use crate::rcc::reg::{APB1ENR, APB1RSTR};
        let remap = self.afio.read(crate::afio::reg::MAPR) >> 13 & 3;
        let (p, i) = if remap == 0 { (0, 11) } else { (1, 8) };
        let pins = u32::from(
            matches!(remap, 0 | 2)
                && matches!(
                    self.gpio[p].pin_mode(i),
                    PinMode::InputFloating | PinMode::InputPull { .. }
                )
                && matches!(self.gpio[p].pin_mode(i + 1), PinMode::OutputAf { .. }),
        );
        let stop = self.dbg.read(crate::dbgmcu::reg::CR) >> 14;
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
