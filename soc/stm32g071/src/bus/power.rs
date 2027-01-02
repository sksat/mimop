//! RM0444 Stop keeps the pre-entry HCLK as the virtual time unit.
use super::*;
use crate::usart::{bit::CR1_UESM, reg::CR1};
use rcc::reg::{BDCR, CCIPR};

impl Stm32g071Bus {
    pub(super) fn read_power(&self, o: u32) -> u32 {
        let idx = (o / 4) as usize;
        self.pwr.get(idx).copied().unwrap_or(0)
            | match idx {
                4 if self.exti.rtc_active() => 1 << 15,
                5 if self.pvd.output() => 1 << 11,
                _ => 0,
            }
    }
    /// RM0444 §4.2.2. PVDRT 7 compares PVD_IN (PB7) with VREFINT.
    pub(super) fn update_pvd(&mut self) {
        const FALLING: [u32; 8] = [2000, 2200, 2400, 2500, 2600, 2800, 2900, 2900];
        const RISING: [u32; 7] = [2100, 2200, 2500, 2600, 2700, 2900, 3000];
        let cr2 = self.pwr[1];
        let fall = FALLING[(cr2 >> 1 & 7) as usize];
        let (mv, window) = match RISING.get((cr2 >> 4 & 7) as usize) {
            Some(&rise) => (self.pvd.vdd_mv(), [fall, rise.max(fall)]),
            None => (
                self.comp.pads[4].unwrap_or(0),
                [self.adc.internal.reference.unwrap_or(1212); 2],
            ),
        };
        if self.pvd.compare(mv, (cr2 & 1 != 0).then_some(window)) {
            let low = u32::from(self.pvd.output()) << 16;
            self.exti.internal(low ^ 1 << 16, low);
            self.update_breaks();
        }
    }
    /// VDD as the programmable voltage detector sees it.
    pub(crate) fn set_vdd_mv(&mut self, mv: u32) {
        self.pvd.set_vdd_mv(mv);
        self.update_pvd();
    }
    /// RM0444 §2.3. The error sets SRAM_PEF.
    pub(crate) fn sram_parity_error(&mut self) -> bool {
        const PARITY_OFF: u32 = 1 << 22;
        if self.programmer.options() & PARITY_OFF != 0 {
            return false;
        }
        self.syscfg2 |= 1 << 8;
        self.update_breaks();
        true
    }
    pub(crate) fn fail_hse(&mut self) -> bool {
        if self.stopped {
            return false;
        }
        self.invalidate_event_cache();
        self.serial.sync(self.tick);
        self.sync_rtc();
        if !self.rcc.fail_hse() {
            return false;
        }
        self.bind_rtc();
        self.sync_watchdogs(self.tick);
        self.clock_tree_changed();
        true
    }
    pub(crate) fn resets(&self) -> bool {
        self.stopped && self.pwr[0] & 7 >= 3
    }
    pub(super) fn shutdown(&self) -> bool {
        self.stopped && self.pwr[0] & 7 == 4
    }
    pub(super) fn wake_levels(&self, port: PortId) -> u16 {
        let p = &self.gpio[port.index()];
        mimop_stm32_common::power::wake_levels(p.pad_levels(), p.external_inputs())
    }
    pub(super) fn sample_wkup(&mut self, id: PortId, before: u16) {
        if self.pwr[2] & 0x3b == 0 {
            return;
        }
        let levels = self.wake_levels(id);
        for (mask, port, pin) in [
            (1, PortId::A, 0),
            (2, PortId::C, 13),
            (8, PortId::A, 2),
            (16, PortId::C, 5),
            (32, PortId::B, 5),
        ] {
            if port != id || self.pwr[2] & mask == 0 {
                continue;
            }

            let high = levels & (1 << pin) != 0;
            if (levels ^ before) & (1 << pin) != 0 && high == (self.pwr[3] & mask == 0) {
                self.pwr[4] |= mask;
            }
        }
    }
    fn kernel(&self, id: UsartId, pclk: u32) -> u32 {
        if id.index() >= 3 {
            return pclk;
        }
        let shift = [0, 2, 10][id.index()];
        match self.rcc.read(CCIPR) >> shift & 3 {
            0 if !self.stopped => pclk,
            1 if !self.stopped => self.rcc.sysclk_hz(),
            2 => 16_000_000,
            3 if self.rcc.read(BDCR) & 2 != 0 => 32768,
            _ => 0,
        }
    }
    fn listening(&self, id: UsartId) -> bool {
        let (g, b) = id.gate();
        self.stopped
            && !self.resets()
            && self.rcc.gate(g, b)
            && self.usart[id.index()].config(CR1).unwrap_or(0) & CR1_UESM != 0
    }
    pub(super) fn serial_clocks(&mut self, restore: bool) {
        let hclk = self.rcc.hclk_hz();
        let pclk = self.rcc.pclk_hz();
        for id in UsartId::ALL {
            let (g, b) = id.gate();
            let kernel = self.kernel(id, pclk);
            let listening = self.listening(id);
            let u = &mut self.usart[id.index()];
            u.set_stop_mode(listening);
            u.set_kernel_ratio(hclk, kernel);
            if !restore {
                u.set_clock_enabled(
                    self.rcc.gate(g, b) && kernel != 0 && (!self.stopped || listening),
                    self.tick,
                );
            }
        }
    }
    pub(crate) fn enter_stop(&mut self) -> Result<(), String> {
        let mode = self.pwr[0] & 7;
        if matches!(mode, 2 | 5..=7) {
            return Err(format!("STM32G071 SLEEPDEEP reserved PWR_CR1.LPMS={mode}"));
        }
        if self.programmer.deadline().is_some() {
            return Err("STM32G071 SLEEPDEEP during FLASH_SR.BSY".into());
        }
        if self.serial.events.next().is_some() {
            return Err("STM32G071 SLEEPDEEP with SPI/I2C transfer in progress".into());
        }
        self.sync_rtc();
        self.stopped = true;
        for id in UsartId::ALL {
            if !self.listening(id) {
                continue;
            }
            if self.usart[id.index()]
                .config(crate::usart::reg::CR3)
                .unwrap_or(0)
                & (2 << 20)
                == 0
            {
                self.stopped = false;
                return Err(format!(
                    "STM32G071 Stop{mode} {} CR3.WUS address match or reserved selection",
                    id.name()
                ));
            }
            if self.kernel(id, self.rcc.pclk_hz()) == 0 {
                self.stopped = false;
                return Err(format!(
                    "STM32G071 Stop{mode} {} CR1.UESM requires HSI16 or ready LSE in RCC_CCIPR",
                    id.name()
                ));
            }
        }
        for t in &mut self.tim {
            t.sync(self.tick);
        }
        self.serial_clocks(false);
        self.sync_watchdogs(self.tick);
        self.bind_rtc();
        self.invalidate_event_cache();
        Ok(())
    }
    pub(super) fn stop_deadline(&self) -> Option<Tick> {
        let next =
            mimop_stm32_common::power::deadline(self.rtc.domain.clock.next, self.iwdg.deadline())
                .into_iter()
                .chain(
                    self.usart
                        .iter()
                        .filter(|u| u.stop_mode())
                        .filter_map(Usart::next_event),
                )
                .chain(self.lptim.deadline())
                .chain(self.serial.i2c.iter().filter_map(|ip| ip.host_deadline()))
                .min();
        self.next_due.set(Some(next));
        next
    }
    pub(crate) fn advance_stop(&mut self, now: Tick) -> bool {
        self.adc.freeze(now.0 - self.tick.0);
        self.tick = now;
        for (i, ip) in self.serial.i2c.iter_mut().enumerate() {
            if ip.host_deadline().is_some_and(|d| d <= now) {
                let listen = i == 0
                    && self.rcc.gate(crate::rcc::reg::APBENR1, 21)
                    && self.rcc.read(crate::rcc::reg::CCIPR) >> 12 & 3 == 2
                    && self.pwr[0] & 7 <= 1;
                ip.stop_input(now, 0, listen);
                self.serial.dirty |= 1 << (2 + i);
                self.serial.events.update(2 + i, ip.next_event());
                self.next_due.set(None);
            }
        }
        for t in &mut self.tim {
            t.resume_clock(now);
        }
        if self.rtc.domain.clock.next.is_some_and(|t| t <= now) {
            self.sync_rtc();
        }
        if self.lptim.configured() || self.iwdg.deadline().is_some_and(|t| t <= now.0) {
            self.sync_watchdogs(now);
        }
        for (i, u) in self.usart.iter_mut().enumerate() {
            if u.stop_mode() {
                u.sync(now);
                self.irq_dirty |= 1 << (10 + i);
                if u.wake_irq() {
                    self.exti.wake_event(i);
                }
                self.next_due.set(None);
            } else {
                u.skip_gated_interval(now);
            }
        }
        self.pwr[4] & 0x3b != 0 || (self.pwr[2] & 0x8000 != 0 && self.exti.rtc_active())
    }
    pub(crate) fn resume_stop(&mut self) {
        self.sync_rtc();
        self.stopped = false;
        self.rcc.wake();
        self.bind_rtc();
        self.sync_watchdogs(self.tick);
        self.serial_clocks(false);
        self.timer_requests.skip_clocks(self.tick);
        self.refresh_tim_clocks();
        self.drive_signals(signal::COMP1 | signal::COMP2, self.comp.value);
        self.update_rtc();
        self.refresh_links();
        self.invalidate_event_cache();
    }
}
