use super::*;
use crate::rcc::reg::*;
use mimop_stm32_common::ip::rtc_v2::{CR as RTC_CR, F411, TAMPCR};

impl<C: F4Chip> Stm32f4Bus<C> {
    pub(super) fn bind_rtc(&mut self) {
        let bd = self.rcc.read(BDCR);
        let div = self.rcc.read(CFGR) >> 16 & 31;
        let (hz, divisor) = match bd & 0x18300 {
            0x8100 if bd & 2 != 0 => (32768, 1),
            0x8200 if self.rcc.read(CSR) & 2 != 0 => (32000, 1),
            0x8300 if !self.stopped && div >= 2 && self.rcc.read(CR) & (1 << 17) != 0 => {
                (self.rcc.hse_hz().unwrap_or(0), div)
            }
            _ => (0, 1),
        };
        self.rtc.clock.bind(hz, self.rcc.clocks().hclk_hz, divisor);
        self.rtc.schedule(!self.stopped);
        self.refresh_auxiliary(0);
    }
    pub(super) fn rtc_lines(&self) -> u32 {
        self.rtc.lines(17, 21, 22)
    }
    pub(super) fn update_rtc(&mut self, old: u32) {
        let new = self.rtc_lines();
        if old != new {
            self.exti.rtc(old, new);
            self.invalidate_exti_irq();
            self.route_rtc_wakeup();
        }
        self.rtc.schedule(!self.stopped);
        self.refresh_auxiliary(0);
    }
    pub(super) fn sync_rtc(&mut self) {
        let old = self.rtc_lines();
        self.rtc.advance(self.now, !self.stopped);
        self.update_rtc(old);
    }
    pub(super) fn sample_rtc(&mut self) {
        self.sync_rtc();
        let old = self.rtc_lines();
        let pin = |port, i: usize| {
            let c = self.gpio(port);
            u8::from(c.external_inputs()[i].unwrap_or_else(|| c.pad_levels() & (1 << i) != 0))
        };
        let second = if C::RTC_AF2 { pin(PortId::A, 0) } else { 0 };
        self.rtc
            .rtc
            .inputs(F411, pin(PortId::C, 13) | (second << 1));
        self.update_rtc(old);
    }
    pub(super) fn rtc_access(&mut self, address: u32, lanes: u32, write: Option<u32>) -> u32 {
        let off = address & 0x3fc;
        if self.rcc.read(BDCR) & 65536 != 0
            || (write.is_some() && self.pwr.read(0, false) & 256 == 0)
        {
            return 0;
        }
        if !C::RTC_AF2 && off == TAMPCR && write.is_some_and(|v| v & 8 != 0) {
            self.attention
                .set_unsupported("unsupported STM32F411 RTC_TAFCR TAMP2 input".into());
            return 0;
        }
        if off == TAMPCR && write.is_some_and(|v| v & 0x7_0000 != 0) {
            self.attention
                .set_unsupported("unsupported STM32F4 RTC_TAFCR alternate pins or output".into());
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
            .access(F411, off, lanes, write)
            .unwrap_or_else(|reason| {
                self.attention
                    .set_unsupported(format!("unsupported STM32F4 {reason} at {address:#x}"));
                0
            });
        self.update_rtc(old);
        result
    }
}
