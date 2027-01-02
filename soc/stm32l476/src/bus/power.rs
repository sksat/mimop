//! RM0351 §§5.3, 6.2.3. Virtual time in Stop uses the last HCLK rate.
//! Restart has zero latency: analog ramp and oscillator settling during
//! wake are outside the instruction-clock model. No CPU ticks accrue then.
use super::*;
use crate::{
    pwr::{bit::*, reg::CR1},
    sleep::StopMode,
    usart::{bit::CR1_UESM, reg as uart},
};

impl Stm32l476Bus {
    pub(super) fn read_power(&self, off: u32) -> u32 {
        use crate::pwr::reg::{SR1, SR2};
        let live = match off {
            SR1 if self.rtc_lines() != 0 => 1 << 15,
            SR2 if self.pvd.output() => 1 << 11,
            _ => 0,
        };
        self.pwr.read(off) | live
    }
    /// RM0351 §5.2.2. The detector has 100 mV of hysteresis. PLS 7 compares
    /// PVD_IN (PB7) with VREFINT.
    pub(super) fn update_pvd(&mut self) {
        const THRESHOLDS: [u32; 7] = [2000, 2200, 2400, 2500, 2600, 2800, 2900];
        let cr2 = self.pwr.read(crate::pwr::reg::CR2);
        let (mv, window) = match THRESHOLDS.get((cr2 >> 1 & 7) as usize) {
            Some(&fall) => (self.pvd.vdd_mv(), [fall, fall + 100]),
            None => (
                self.comp.pads[4].unwrap_or(0),
                [self.adc.internal.reference.unwrap_or(1212); 2],
            ),
        };
        if self.pvd.compare(mv, (cr2 & 1 != 0).then_some(window)) {
            let low = u32::from(self.pvd.output()) << 16;
            self.exti.internal(low ^ 1 << 16, low);
            self.dirty.exti = true;
            self.update_breaks();
        }
    }
    /// VDD as the programmable voltage detector sees it.
    pub(crate) fn set_vdd_mv(&mut self, mv: u32) {
        self.pvd.set_vdd_mv(mv);
        self.update_pvd();
    }
    /// RM0351 §2.4.1. The error sets SPF.
    pub(crate) fn sram_parity_error(&mut self) -> bool {
        const PARITY_OFF: u32 = 1 << 24;
        if self.programmer.options() & PARITY_OFF != 0 {
            return false;
        }
        self.syscfg.parity_error();
        self.update_breaks();
        true
    }
    pub(crate) fn fail_hse(&mut self) -> bool {
        if self.power.stopped() {
            return false;
        }
        self.rcc.sync(self.now);
        self.sync_rtc();
        if !self.rcc.fail_hse() {
            return false;
        }
        self.dirty.rcc = true;
        self.dirty.adc = true;
        self.bind_rtc();
        self.sync_watchdogs(self.now);
        self.refresh_timers();
        self.update_breaks();
        self.refresh_serial();
        self.bind_signal_clocks();
        self.check_limits();
        true
    }
    pub(crate) fn reset_wake(&self) -> bool {
        self.pwr.read(crate::pwr::reg::SR1) & WUF != 0
            || (self.pwr.read(crate::pwr::reg::CR3) & EIWUL != 0 && self.rtc_lines() != 0)
    }
    pub(crate) fn enter_sleep(&mut self, deep: bool) -> Result<(), &'static str> {
        if !deep {
            self.power = PowerState::Sleep;
            return Ok(());
        }
        if self.programmer.deadline().is_some() {
            return Err("STM32L476 SLEEPDEEP during FLASH_SR.BSY");
        }
        let cr = self.pwr.read(CR1);
        let rtc_enabled = self.rcc.read(BDCR) & (1 << 15) != 0;
        let mode = match cr & LPMS {
            0 => StopMode::Stop0,
            1 => StopMode::Stop1,
            2 if cr & LPR != 0 => return Err("unsupported STM32L476 Stop2 while LPR is set"),
            2 => StopMode::Stop2,
            3 => StopMode::Standby,
            4 => StopMode::Shutdown,
            _ => return Err("STM32L476 SLEEPDEEP reserved PWR_CR1.LPMS"),
        };
        if matches!(mode, StopMode::Stop0 | StopMode::Stop1 | StopMode::Stop2) {
            for id in UsartId::ALL {
                let (en, b) = id.gate();
                if (mode != StopMode::Stop2 || id == UsartId::Lpuart1)
                    && self.rcc.gate(en, b)
                    && self.usart(id).peek(uart::CR1).unwrap_or(0) & CR1_UESM != 0
                {
                    if !self.rcc.stop_kernel_available(id) {
                        return Err(
                            "STM32L476 Stop USART_CR1.UESM requires HSI16 or enabled LSE in RCC_CCIPR",
                        );
                    }
                    if self.usart(id).peek(uart::CR3).unwrap_or(0) & (2 << 20) == 0 {
                        return Err(
                            "STM32L476 Stop USART_CR3.WUS address match or reserved selection",
                        );
                    }
                }
            }
        }
        self.sync(self.now);
        if rtc_enabled {
            self.sync_rtc();
        }
        self.rcc.stop_sai();
        self.power = PowerState::Stop { mode };
        if rtc_enabled {
            self.bind_rtc();
        }
        self.sync_watchdogs(self.now);
        self.refresh_serial();
        self.deadline.set(None);
        Ok(())
    }
    pub(crate) fn wake(&mut self) {
        let stopped = self.power.stopped();
        let rtc_enabled = stopped && self.rcc.read(BDCR) & (1 << 15) != 0;
        if rtc_enabled {
            self.sync_rtc();
        }
        self.power = PowerState::Run;
        if stopped {
            self.rcc.wake();
            self.bind_signal_clocks();
            self.drive_signals(signal::COMP1 | signal::COMP2, self.comp.value);
            self.route_rtc_wakeup();
            if rtc_enabled {
                self.bind_rtc();
            }
            self.sync_watchdogs(self.now);
            self.dirty.rcc = true;
            self.refresh_serial();
            self.deadline.set(None);
            self.check_limits();
        }
    }
    fn listening(&self, id: UsartId) -> bool {
        let PowerState::Stop { mode } = self.power else {
            return false;
        };
        if self.power.resets() {
            return false;
        }
        let (en, b) = id.gate();
        (id == UsartId::Lpuart1 || mode != StopMode::Stop2)
            && self.rcc.gate(en, b)
            && self.rcc.stop_kernel(id) != 0
            && self.usart(id).peek(uart::CR1).unwrap_or(0) & CR1_UESM != 0
    }
    pub(super) fn serial_clock(&self, id: UsartId) -> (u32, bool) {
        let (en, b) = id.gate();
        if !self.rcc.gate(en, b) {
            return (0, false);
        }
        let kernel = if self.power.stopped() {
            if self.listening(id) {
                self.rcc.stop_kernel(id)
            } else {
                0
            }
        } else {
            self.rcc.kernel_hz(id)
        };
        (kernel, kernel != 0)
    }
    pub(super) fn bind_serial_clocks(&mut self, refresh: bool) {
        let hclk = self.rcc.hclk_hz();
        for id in UsartId::ALL {
            let (kernel, enabled) = self.serial_clock(id);
            let listening = self.power.stopped() && enabled;
            let u = &mut self.usart[id.index()];
            if refresh && !enabled && !u.clock_enabled() {
                continue;
            }
            self.usart_rtc_events.invalidate(1 << id.index());
            self.dirty.usart(id);
            u.set_stop_mode(listening);
            u.set_kernel_ratio(hclk, kernel);
            if refresh {
                u.set_clock_enabled(enabled, self.now);
            }
        }
    }
    pub(super) fn stop_deadline(&self) -> Option<Tick> {
        self.usart
            .iter()
            .filter(|u| u.stop_mode())
            .filter_map(Usart::next_event)
            .chain(self.links.i2c.iter().filter_map(|ip| {
                ip.host_deadline()
                    .map(|d| Tick(d.0.saturating_add(self.links.stopped_ticks)))
            }))
            .chain(self.iwdg.deadline().map(Tick))
            .chain(self.lptim.deadline())
            .chain(self.rtc.clock.next)
            .chain(self.rcc.stop_deadline())
            .min()
    }
    pub(super) fn advance_stop(&mut self, now: Tick) -> bool {
        let due = self.next_event().is_some_and(|t| t <= now);
        if due {
            self.dirty.rcc = true;
        }
        let crystal_ready = self.rcc.stop_deadline().is_some_and(|t| t <= now);
        if self.adc_enabled() {
            self.adc.freeze(now.0 - self.now.0);
        }
        let delta = now.0 - self.now.0;
        if self.rcc.gate(0x60, 24) {
            self.dfsdm.freeze(delta);
        }
        self.links.stopped_ticks += delta;
        let local = Tick(now.0 - self.links.stopped_ticks);
        for (i, ip) in self.links.i2c.iter_mut().enumerate() {
            if ip.host_deadline().is_some() {
                let listen = !self.power.resets()
                    && (i == 2
                        || !matches!(
                            self.power,
                            PowerState::Stop {
                                mode: StopMode::Stop2
                            }
                        ))
                    && self.rcc.gate(crate::rcc::reg::APB1ENR1, 21 + i as u8)
                    && self.rcc.read(crate::rcc::reg::CCIPR) >> (12 + 2 * i) & 3 == 2;
                ip.stop_input(local, delta, listen);
                self.dirty.links |= 1 << (3 + i);
                self.links.events.update(3 + i, ip.next_event());
            }
        }
        self.pwr.skip_stop(now.0 - self.now.0);
        self.timer_cache.events.invalidate_all();
        for id in self.timer_cache.enabled {
            self.tim[id.index()].resume_clock(now);
        }
        for id in UsartId::ALL {
            if self.usart[id.index()].stop_mode() {
                self.dirty.usart(id);
                self.usart[id.index()].sync(now);
            } else {
                self.usart[id.index()].skip_gated_interval(now);
            }
        }
        self.now = now;
        if due && (crystal_ready || self.rtc.clock.next.is_some_and(|t| t <= now)) {
            self.sync_rtc();
        }
        self.rcc.skip_stop(now);
        if crystal_ready {
            self.bind_rtc();
        }
        self.timer_requests.skip_clocks(now);
        self.sync_watchdogs(now);
        if crystal_ready {
            self.refresh_serial();
        }
        self.route_tx();
        due
    }
}
