//! RM0433 §§6, 8.5. RUN_D3 keeps D3 clocked.
use super::*;
use mimop_stm32_common::ip::dma_channel::ChannelDmaPort;
use usart::bit::{CR1_UE, CR1_UESM};

impl Stm32h743Bus {
    pub(crate) fn enter_cstop(&mut self) -> Result<(), &'static str> {
        if self.flash_if.partial() {
            return Err("FLASH WBNE prevents Stop");
        }
        let mode = self.pwr.deep_mode()?;
        let armed = CR1_UE | CR1_UESM;
        if mode != PowerState::Standby {
            for id in UsartId::ALL {
                if !(mode == PowerState::StopRunD3 && id == UsartId::Lpuart1)
                    && self.rcc.usart_enabled(id)
                    && self.usart(id).peek(usart::reg::CR1).unwrap_or(0) & armed == armed
                    && self.rcc.usart_stop_kernel(id).is_none()
                {
                    return Err("Stop with USART/LPUART UESM requires HSI/CSI/LSE kernel");
                }
            }
        }
        // Gating already disconnects the wire and drops incoming frames.
        if self.eth.enabled() {
            self.eth.stop(self.now);
        }
        self.sync_rtc(self.now);
        self.power = mode;
        self.schedule_rtc();
        self.sync_watchdogs(self.now);
        self.refresh_security();
        self.refresh_qspi();
        self.refresh_fdcan();
        self.refresh_adc();
        self.bind_stop_usarts();
        self.deadline.set(None);
        Ok(())
    }

    fn bind_stop_usarts(&mut self) {
        let d3 = self.power == PowerState::StopRunD3;
        let hclk = self.rcc.clocks().hclk_hz;
        for id in UsartId::ALL {
            // D3 stays in DRun under RUN_D3, so LPUART1 keeps its Run binding.
            if d3 && id == UsartId::Lpuart1 {
                continue;
            }
            let listening = self.rcc.usart_enabled(id)
                && self.usart(id).peek(usart::reg::CR1).unwrap_or(0) & (CR1_UE | CR1_UESM)
                    == (CR1_UE | CR1_UESM)
                && self.rcc.usart_stop_kernel(id).is_some();
            let active = listening;
            let kernel = if active {
                self.rcc.usart_hz(id).unwrap_or(0)
            } else {
                0
            };
            let u = &mut self.usart[id as usize];
            u.set_stop_mode(listening);
            u.set_kernel_ratio(hclk, kernel);
            u.set_clock_enabled(active, self.now);
        }
    }

    pub(crate) fn advance_stop(&mut self, now: Tick) -> u64 {
        if self.rtc.next.is_some_and(|t| t <= now) {
            self.sync_rtc(now);
        }
        self.sync_watchdogs(now);
        let delta = now.0 - self.now.0;
        if self.adc.model.dfsdm_enabled {
            self.adc.model.dfsdm.freeze(delta);
        }
        let d3_due = self.power == PowerState::StopRunD3
            && self.d3_next_event().is_some_and(|due| due <= now);
        if delta != 0 || d3_due {
            if self.eth.enabled() {
                self.eth.skip_stopped(now, delta);
            }
            for t in &mut self.tim {
                t.resume_clock(now);
            }
            self.timer_requests.skip_clocks(now);
            // RUN_D3 keeps only the D3 domain clocked; D1/D2 stay frozen either way.
            let d3 = self.power == PowerState::StopRunD3;
            for (i, u) in self.usart.iter_mut().enumerate() {
                if d3 && i == UsartId::Lpuart1 as usize {
                    continue;
                }
                if u.stop_mode() {
                    if u.sync_with_events(now) {
                        self.usart_lines_dirty = 0x1ff;
                    }
                } else {
                    u.skip_gated_interval(now);
                }
            }
            for (i, spi) in self.links.spi.iter_mut().enumerate() {
                if !(d3 && i == SpiId::Spi6 as usize) {
                    spi.skip_gated_interval(delta);
                }
            }
            for (i, i2c) in self.links.i2c.iter_mut().enumerate() {
                if !(d3 && i == I2cId::I2c4 as usize) {
                    i2c.skip_gated_interval(delta);
                    if i2c.host_deadline().is_some_and(|d| d <= now) {
                        let id = I2cId::ALL[i];
                        let (reg, shift) = id.selector();
                        let listen = self.power != PowerState::Standby
                            && self.rcc.link_enabled(id.gate())
                            && self.rcc.read(reg).unwrap_or(0) >> shift & 3 >= 2;
                        i2c.stop_input(now, 0, listen);
                        self.links.dirty |= 1 << (6 + i);
                        self.links_dirty = true;
                        self.deadline.set(None);
                    }
                }
            }
            if d3 {
                while self.now < now || self.d3_next_event().is_some_and(|due| due <= self.now) {
                    let at = self.d3_next_event().unwrap_or(now).min(now);
                    self.sync_d3_step(at, true);
                }
            }
            self.links.events.invalidate_all();
            self.refresh_link_deadline();
            self.now = now;
        }
        self.sample_ports();
        delta
    }

    pub(super) fn d3_peripheral_deadline(&self) -> Option<Tick> {
        [
            self.adc.next,
            self.usart[UsartId::Lpuart1 as usize].next_event(),
            self.links.spi[SpiId::Spi6 as usize].next_event(),
            self.links.i2c[I2cId::I2c4 as usize].next_event(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn d3_next_event(&self) -> Option<Tick> {
        let peripheral = self.d3_peripheral_deadline();
        let dma = self.bdma_due().then_some(self.now);
        [peripheral, dma].into_iter().flatten().min()
    }

    fn bdma_due(&self) -> bool {
        self.bdma_running() && (0..8).any(|i| self.bdma.serviceable(i, self.request(0, i)))
    }

    pub(crate) fn exit_stop(&mut self) -> Result<(), &'static str> {
        let run_d3 = self.power == PowerState::StopRunD3;
        self.sync_rtc(self.now);
        self.power = PowerState::Run;
        if !run_d3 {
            self.pwr.exit_stop();
        }
        self.rcc.exit_stop(run_d3)?;
        self.schedule_rtc();
        self.sync_watchdogs(self.now);
        self.refresh()?;
        self.check_limits()
    }
}
