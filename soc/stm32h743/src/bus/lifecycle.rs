use super::*;
use mimop::state::StateError;

impl Stm32h743Bus {
    pub fn load_flash(&mut self, offset: usize, bytes: &[u8]) {
        self.flash_if.repair(offset, bytes.len());
        self.memory[0][offset..offset + bytes.len()].copy_from_slice(bytes);
    }

    pub(crate) fn auxiliary_voltage(&self, ch: u8) -> Option<u32> {
        if (200..205).contains(&ch) {
            return self.adc.comp.pads[(ch - 200) as usize];
        }
        if (205..207).contains(&ch) {
            return self.adc.opamp2_minus[(ch - 205) as usize];
        }
        self.adc.model.internal_voltage(ch)
    }
    pub(crate) fn fresh(&self) -> Self {
        let (hz, bypass) = self.rcc.input();
        let mut fresh = Self::with_config(crate::Config {
            part: self.part(),
            package: self.package,
            hse_hz: hz,
            hse_bypass: bypass,
            lse_hz: self.rcc.lse_hz,
        });
        fresh.adc.comp.pads = self.adc.comp.pads;
        fresh.adc.opamp2_minus = self.adc.opamp2_minus;
        if self.caches.is_some() {
            fresh.enable_exact_cache();
        }
        fresh.adc.model.inherit_pads(&self.adc.model);
        fresh
    }

    // Reset cannot retract completed output,
    // queued serial input or externally driven GPIO levels.
    pub(crate) fn reset_at(&mut self, now: Tick, cause: mimop_stm32_common::ip::ResetCause) {
        self.sync(now);
        self.sync_rtc(now);
        self.rcc.system_reset(cause);
        self.sd = Default::default();
        if self.caches.take().is_some() {
            self.enable_exact_cache();
        }
        self.reset_usb();
        self.crc = Default::default();
        self.iwdg = mimop_stm32_common::ip::iwdg::Iwdg::new(mimop_stm32_common::ip::iwdg::H7);
        self.wwdg = mimop_stm32_common::ip::wwdg::Wwdg::new(mimop_stm32_common::ip::wwdg::H7);
        self.qspi.reset();
        self.reset_fdcan();
        self.eth.reset(now, self.rcc.clocks().cpu_hz.into());
        let swapped = self.flash_if.swapped();
        self.flash_if.reset();
        if self.flash_if.swapped() != swapped {
            self.memory[0].rotate_left(1 << 20);
        }
        if self.flash_if.options() & 16 == 0 {
            self.write_iwdg(0, 0xcccc, !0);
        }

        let standby = self.power == PowerState::Standby;
        self.power = PowerState::Run;
        self.reset_rtc();
        self.pwr.system_reset(standby);
        self.break_locks = 0;
        self.lockup_break = false;
        self.break_active = false;
        self.update_pvd();
        self.cccsr = 0;
        self.pmcr = syscfg::pmcr_reset(self.package);
        self.reset_adc();
        self.axi = Default::default();
        self.exticr = [0; 4];
        self.dma = Default::default();
        self.dma2d = None;
        self.mdma = Default::default();
        self.bdma = Default::default();
        self.mux2 = Default::default();
        self.mux2_inputs = None;
        self.mux = Default::default();
        self.fmc = Default::default();
        self.rng = Default::default();
        self.hrtim = None;
        // RM0433 RCC: no dedicated RAMECC gate or peripheral reset.
        *self.ramecc = Default::default();
        self.refresh_ramecc();
        if let Some(h) = &mut self.security {
            **h = Default::default()
        }
        self.exti = Exti::default();
        self.timer_requests.clear();
        self.tim = TimId::ALL.map(Tim::new);
        self.routes = Default::default();
        self.attention.take_unsupported();
        // RM0433 Rev 9 describes no RAM clearing on system reset. Hubris relies on
        // retention for its measurement handoff. RAM lost in Standby is unspecified.
        for id in PortId::ALL {
            self.gpio[id as usize].reset_registers(self.package.bond(id));
        }
        let mut links = spi_i2c::Links::new();
        links.inherit_ports(&mut self.links);
        self.dirty_ports = 0x7ff;
        self.links = links;
        self.reroute_ports();
        self.bind_links();
        self.sample_ports();
        self.invalidate_groups();
        for u in &mut self.usart {
            u.reset();
            u.bind_cts(false);
            u.set_kernel_clock(1, 1, now);
            u.set_clock_enabled(false, now);
        }
    }

    /// Between timer, AF and serial mutations the minimum is stable, including an empty queue.
    #[inline]
    pub fn next_event(&self) -> Option<Tick> {
        match self.deadline.get() {
            Some(t) => t,
            None => self.refresh_deadline(),
        }
    }

    // Register saves/restores cost 18 of 20 Ir per call. This split depends on LLVM
    // inlining the #[inline] hit into advance_to / the batch loop while #[inline(never)]
    // keeps the fill prologue out. Re-measure busy_loop step_one with the icount gate
    // whenever advance_to, next_event or the H743 batch loop changes.
    #[inline(never)]
    fn refresh_deadline(&self) -> Option<Tick> {
        if matches!(self.power, PowerState::Stop | PowerState::StopRunD3) {
            let mut t = self
                .usart
                .iter()
                .filter(|u| u.stop_mode())
                .filter_map(Usart::next_event)
                .chain(self.links.i2c.iter().filter_map(|ip| ip.host_deadline()))
                .chain(self.iwdg.deadline().map(Tick))
                .chain(self.lptim.deadline())
                .chain(self.rtc.next)
                .min();
            if self.power == PowerState::StopRunD3 {
                t = t.into_iter().chain(self.d3_peripheral_deadline()).min();
            }
            self.deadline.set(Some(t));
            return t;
        }
        if self.power.deep() {
            let t = self
                .iwdg
                .deadline()
                .map(Tick)
                .into_iter()
                .chain(self.rtc.next)
                .min();
            self.deadline.set(Some(t));
            return t;
        }
        let mut other = self.non_adc_deadline();
        if let Some(nand) = &self.nand {
            other = mimop_stm32_common::boundary::earliest(other, nand.deadline());
        }
        if self.adc.next.is_some() {
            self.adc
                .batch_end
                .set(self.circular_deadline(other.unwrap_or(Tick(u64::MAX))));
        }
        let t = other.into_iter().chain(self.adc_deadline()).min();
        self.deadline.set(Some(t));
        t
    }

    fn non_adc_deadline(&self) -> Option<Tick> {
        self.usart_events.refresh(|i| self.usart[i].next_event());
        self.timer_events.refresh(|i| {
            let t = &self.tim[i];
            if !t.counting() && t.filter_deadline().is_none() {
                return None;
            }
            let mask = &self.routes.channels[i];
            let output = if mask.contains(&true) {
                t.output_deadline(mask).or_else(|| t.auto_enable_deadline())
            } else {
                None
            };
            mimop_stm32_common::boundary::earliest(self.timer_requests.next_event(i, t), output)
        });
        self.usart_events
            .next()
            .into_iter()
            .chain(self.timer_events.next())
            .chain(self.hrtim.as_ref().and_then(|h| h.deadline()))
            .chain(self.timer_requests.deadline(self.now))
            .chain(self.timer_requests.clock_deadline())
            .chain(self.links.deadline())
            .chain(self.can.due())
            .chain(self.iwdg.deadline().map(Tick))
            .chain(self.lptim.deadline())
            .chain(self.rtc.next)
            .chain(self.wwdg.deadline().map(Tick))
            .chain(self.usb[1].due)
            .chain(self.dma2d_due())
            .chain(self.eth.deadline())
            .chain(self.flash_if.next())
            .chain(
                self.sd
                    .deadline(&self.fmc)
                    .filter(|_| self.rcc.fmc_enabled())
                    .map(Tick),
            )
            .min()
    }

    pub(crate) fn advance_to(&mut self, now: Tick) -> bool {
        if self.next_event().is_some_and(|t| t <= now) {
            self.sync(now);
            true
        } else {
            self.now = now;
            false
        }
    }

    pub(crate) fn validate(&self, tick: Tick) -> Result<(), StateError> {
        self.validate_links()?;
        if self.security.as_ref().is_some_and(|h| {
            !h.hash.valid(tick.0, self.security_div(HASH))
                || !h.cryp.valid(tick.0, self.security_div(CRYP))
        }) || !self.valid_adc(tick)
            || !self.flash_if.valid(tick)
            || !self.valid_rtc()
            || self.now != tick
            || !self.valid_qspi(tick)
            || !self.can.valid()
            || !self.eth.valid(tick)
            || self.caches.as_ref().is_some_and(|c| !c.valid())
            || !self.sd.valid()
            || self
                .sdram
                .iter()
                .flatten()
                .any(|d| !d.len().is_power_of_two() || !(1 << 20..=1 << 28).contains(&d.len()))
            || self.nand.as_ref().is_some_and(|d| !d.valid())
            || self.external.iter().flatten().any(|d| !d.valid())
            || !self.valid_checks()
            || self.ramecc_irq != self.ramecc.iter().any(ramecc::Ramecc::irq)
            || self
                .ramecc
                .iter()
                .zip(ramecc::COUNTS)
                .any(|(r, n)| !r.valid(n))
            || !self.axi.valid()
            || self.break_locks & !0xfecc != 0
            || self.pmcr & !crate::syscfg::PMCR_MASK != 0
            || self
                .memory
                .iter()
                .zip(m::WINDOWS)
                .any(|(b, (_, size))| b.len() != size as usize)
            || self
                .tim
                .iter()
                .zip(TimId::ALL)
                .any(|(t, id)| !t.valid_saved_state(id))
            || !self.timer_requests.valid_for(TimId::ALL)
            || !self.valid_dma()
            || self.dma2d.as_ref().is_some_and(|d| !d.valid())
            || !self.mdma.valid()
            || !self.valid_bdma()
            || !self.rcc.valid_saved_state()
            || (self.pwr.oden && self.pwr.read(24) != Some(0xe000))
            || !matches!(self.pwr.read(24), Some(0x4000 | 0x6000 | 0xa000 | 0xe000))
            || PortId::ALL
                .into_iter()
                .any(|id| !self.gpio(id).valid_saved_state(self.package.bond(id)))
            || UsartId::ALL.into_iter().any(|id| {
                let u = self.usart(id);
                if id == UsartId::Lpuart1 {
                    let Ok(ratio) = self.rcc.usart_ratio(id) else {
                        return true;
                    };
                    if !u.valid_kernel_state(tick, ratio.is_some())
                        || ratio.is_some_and(|r| r != u.id().ratio())
                    {
                        return true;
                    }
                }
                !u.valid_saved_state() || !u.id().valid(id)
            })
        {
            return Err(StateError::InvalidState(
                "STM32H743 memory, clock or peripheral state".into(),
            ));
        }
        Ok(())
    }
}
