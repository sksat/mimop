use super::*;

use mimop_stm32_common::ip::rtc_v2::{CR as RTC_CR, L476, TAMPCR};

impl Stm32l476Bus {
    pub(super) fn bind_rtc(&mut self) {
        let bd = self.rcc.read(BDCR);

        let (hz, divisor) = match bd & 0x18300 {
            0x8100 if bd & 2 != 0 => (32768, 1),
            0x8200 if !self.power.shutdown() && self.rcc.read(CSR) & 2 != 0 => (32000, 1),
            0x8300 if !self.power.stopped() && self.rcc.read(CR) & (1 << 17) != 0 => {
                (self.rcc.hse_hz.unwrap_or(0), 32)
            }
            _ => (0, 1),
        };
        self.rtc.clock.bind(hz, self.rcc.hclk_hz(), divisor);
        self.rtc.schedule(!self.power.stopped());
        self.usart_rtc_events
            .update(self.usart.len(), self.rtc.clock.next);
        self.deadline.set(None);
    }
    pub(super) fn rtc_lines(&self) -> u32 {
        self.rtc.lines(18, 19, 20)
    }
    pub(super) fn route_rtc_wakeup(&mut self) {
        let wakeup = self.rtc.rtc.interrupts()[2];
        self.drive_signals(signal::RTC_WAKEUP, u32::from(wakeup) * signal::RTC_WAKEUP);
    }
    pub(super) fn update_rtc(&mut self, old: u32) {
        if self.lptim.configured() {
            self.lptim.rtc([self.rtc.rtc.timer_triggers(); 2], self.now);
        }
        self.route_rtc_wakeup();
        let new = self.rtc_lines();
        if old != new {
            self.exti.internal(old, new);
            self.dirty.exti = true;
        }
        self.rtc.schedule(!self.power.stopped());
        self.usart_rtc_events
            .update(self.usart.len(), self.rtc.clock.next);
        self.deadline.set(None);
    }
    pub(super) fn sync_rtc(&mut self) {
        let old = self.rtc_lines();
        self.rtc.advance(self.now, !self.power.stopped());
        self.update_rtc(old);
    }
    pub(super) fn sample_rtc(&mut self) {
        self.sync_rtc();
        let old = self.rtc_lines();
        let level = |id, pin: usize| {
            let port = self.gpio(id);
            u8::from(
                port.external_inputs()[pin].unwrap_or_else(|| port.pad_levels() & (1 << pin) != 0),
            )
        };
        self.rtc
            .rtc
            .inputs(L476, level(PortId::C, 13) | (level(PortId::A, 0) << 1));
        self.update_rtc(old);
    }
    pub(super) fn rtc_access(&mut self, address: u32, lanes: u32, write: Option<u32>) -> u32 {
        let off = address & 0x3fc;
        if self.rcc.read(BDCR) & 65536 != 0 || (write.is_some() && self.pwr.read(0) & 256 == 0) {
            return 0;
        }
        if off == TAMPCR && write.is_some_and(|v| v & 32 != 0) {
            self.attention
                .set_unsupported("unsupported STM32L476 RTC_TAMPCR TAMP3 input".into());
            return 0;
        }
        if write.is_some() && matches!(off, RTC_CR | TAMPCR) {
            self.sample_rtc();
        } else {
            self.sync_rtc();
        }
        let old = self.rtc_lines();
        let result = self
            .rtc
            .access(L476, off, lanes, write)
            .unwrap_or_else(|reason| {
                self.attention
                    .set_unsupported(format!("unsupported STM32L476 {reason} at {address:#x}"));
                0
            });
        self.update_rtc(old);
        result
    }
}
