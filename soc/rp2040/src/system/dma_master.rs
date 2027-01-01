use super::*;
#[cfg(test)]
mod shadow;

impl Rp2040System {
    pub(super) fn dma_alone(&self) -> bool {
        self.core0.is_sleeping() && (!self.core1.is_running() || self.core1.is_sleeping())
    }

    // RP2040 §2.5.2–3. Each grant can rewrite the next one. Only memory
    // and channel or sniffer writes are local, so DREQ cannot change between a
    // refused grant and the next peripheral deadline. Leave pacing timers
    // to step_one: their pulses can arrive before that deadline.
    #[inline(never)]
    pub(super) fn run_sleeping_dma(&mut self, end: Tick) {
        self.bus.reset_banks();
        let start = self.current_tick.0;
        let Some(mut blocked) = self
            .dma
            .waiting_for_dreq(|n| dreq_asserted(&self.periph, n))
        else {
            self.escape_sleeping_dma();
            return;
        };
        // Local writes cannot change the IRQ routing registers.
        let routed = self.dma.has_irq_enabled();
        let mut irq = false;
        let mut pio = pio_next_due(&self.periph);
        // §2.19, §3.2. Local DMA writes leave the mux, pads and other
        // GPIO drivers stable. Only a component control pin driven by a PIO
        // needs every edge. Other component pins are sampled after the window.
        let p = &self.periph;
        let quiet = (pio < end.0 && !p.spi_bus.needs_precise_gpio(&p.io_bank0, false))
            .then(|| QuietGpioResolve::new(p));
        'window: while self.current_tick < end && !self.dma.has_pending_settle() {
            let Some((mut ch, mut t)) = self
                .dma
                .peek_transfer_with(|n| dreq_asserted(&self.periph, n))
            else {
                self.current_tick = Tick(end.0.min(pio));
                if self.current_tick == end {
                    break;
                }
                self.sleeping_pio(&mut pio, &mut blocked, quiet.as_ref());
                self.current_tick.advance_one();
                continue;
            };
            // §2.5.6.2. Read each item only when granted: a previous
            // write may have changed the source, destination or stride.
            loop {
                let (src, dst, size) = (t.read_addr, t.write_addr, t.data_size);
                let reg = dst & !0x3000;
                let offset = reg.wrapping_sub(0x5000_0000);
                let controller_write = offset < 0x300 || offset & !3 == 0x438;
                if (src | dst) & (size - 1) != 0
                    || !(controller_write || dst.wrapping_sub(0x2000_0000) < 264 * 1024)
                {
                    break 'window;
                }
                // §2.5.2–3. Include the grant on the next PIO tick.
                // Settle that tick before asking for another grant.
                let mut copied = false;
                if controller_write && size == 4 {
                    let limit = end.0.min(pio.saturating_add(1)) - self.current_tick.0;
                    let mut n = self.bus.replay_dma(&mut self.dma, blocked, limit, ch);
                    #[cfg(test)]
                    if n > 0 && self.current_tick.0 + n - 1 != pio {
                        self.finish_idle_pio(Tick(self.current_tick.0 + n));
                        shadow::compare(self, Tick(self.current_tick.0 + n));
                    }
                    // §2.5.2–3. Replay guards already exclude pending
                    // settlement and routed IRQs. Re-arbitrate directly
                    // if neither deadline has been reached.
                    if n != 0 && n < limit {
                        self.current_tick.0 += n;
                        let Some(next) = self.dma.uncontested_transfer(blocked) else {
                            break;
                        };
                        (ch, t) = next;
                        continue;
                    }
                    if n == 0 {
                        n = self.sleeping_words(ch, src, dst, &mut blocked, limit);
                    }
                    if n > 0 {
                        self.current_tick.0 += n - 1;
                        copied = true;
                    }
                } else if !controller_write && t.incr_read && t.incr_write && self.dma.can_burst() {
                    let limit = end.0.min(pio.saturating_add(1)) - self.current_tick.0;
                    let n = limit.min(u64::from(self.dma.remaining(ch))) as u32;
                    if n > 1 && self.bus.sleeping_dma_copy(src, dst, n * size) {
                        self.dma.commit_copy(ch, n);
                        self.current_tick.0 += u64::from(n - 1);
                        copied = true;
                    }
                }
                if !copied {
                    let value = if size == 4 {
                        let Some(v) = self
                            .bus
                            .peek_read32(src)
                            .or_else(|| self.sleeping_dma_register(src))
                        else {
                            break 'window;
                        };
                        v
                    } else if size == 2 {
                        let Ok(v) = self.bus.read16(&MasterId::Dma, src) else {
                            break 'window;
                        };
                        u32::from(v)
                    } else {
                        let Ok(v) = self.bus.read8(&MasterId::Dma, src) else {
                            break 'window;
                        };
                        u32::from(v)
                    };
                    let value = self.dma.process_data(ch, value);
                    // RP2350 §12.6.1 contrasts RP2040's early completion.
                    // A trigger, including a self-trigger, observes retirement.
                    self.dma.commit_transfer(ch);
                    if controller_write {
                        // Match SystemBus's subword read-modify-write, including aliases.
                        let value = if size == 4 {
                            value
                        } else {
                            let shift = (offset & 3) * 8;
                            let mask = ((1u32 << (size * 8)) - 1) << shift;
                            (self.dma.read_reg(offset & !3) & !mask) | ((value << shift) & mask)
                        };
                        self.dma
                            .write_sleeping(dst & !3, value, &mut blocked, self.current_tick);
                    } else {
                        self.bus.sleeping_dma_write(dst, size, value);
                    }
                }
                if self.dma.has_pending_settle() {
                    self.dma.settle();
                }

                if self.current_tick.0 == pio {
                    self.sleeping_pio(&mut pio, &mut blocked, quiet.as_ref());
                }
                if routed && self.dma.ints0() | self.dma.ints1() != 0 {
                    irq = true;
                    break 'window;
                }
                self.current_tick.advance_one();
                if self.current_tick == end || self.dma.has_pending_settle() {
                    break 'window;
                }
                // A trigger or chain can leave a different sole contender.
                let Some(next) = self.dma.uncontested_transfer(blocked) else {
                    break;
                };
                (ch, t) = next;
            }
        }
        // An IRQ exit retires the current grant before advancing time.
        self.finish_idle_pio(Tick(self.current_tick.0 + u64::from(irq)));
        let elapsed = self.current_tick.0 - start;
        self.profile.add_total_steps(elapsed);
        self.profile.add_irq_checks(elapsed);
        if self.periph.timer.has_armed_alarms() {
            self.profile.add_timer_settles(elapsed);
        }
        if irq {
            // No other source is due. Latch the line before advancing,
            // including exception stacking on the empty bus.
            self.batch_exits += 1;
            self.profile.inc_total_steps();
            if self.periph.timer.has_armed_alarms() {
                self.profile.inc_timer_settles();
            }
            self.settle_dma_irqs();
            self.check_pending_irqs();
            self.current_tick.advance_one();
        } else if self.current_tick < end {
            self.escape_sleeping_dma();
        }
    }

    // §2.5.2–3. Re-arbitrate after every write. A final SRAM word
    // cannot begin a bulk copy, so it can stay in the register loop.
    fn sleeping_words(
        &mut self,
        mut ch: usize,
        mut src: u32,
        mut dst: u32,
        blocked: &mut u32,
        limit: u64,
    ) -> u64 {
        let mut n = 0;
        while n < limit {
            let offset = (dst & !0x3000).wrapping_sub(0x5000_0000);
            let controller = offset < 0x300 || offset == 0x438;
            if (src | dst) & 3 != 0
                || (!controller
                    && (dst.wrapping_sub(0x2000_0000) >= 264 * 1024 || self.dma.remaining(ch) != 1))
            {
                break;
            }
            let Some(v) = self.bus.peek_read32(src) else {
                break;
            };
            let v = self.dma.retire_sleeping(ch, v);
            if controller {
                self.dma
                    .write_sleeping(dst, v, blocked, Tick(self.current_tick.0 + n));
            } else {
                self.bus.sleeping_dma_write(dst, 4, v);
            }
            n += 1;
            if self.dma.has_pending_settle() || self.dma.ints0() | self.dma.ints1() != 0 {
                break;
            }
            let Some(next) = self.dma.uncontested_word(*blocked) else {
                break;
            };
            (ch, src, dst) = next;
        }
        n
    }

    // RP2040 §2.5.3. A read must leave DREQ and the next deadline intact.
    // FIFO pops, interrupt clears and unknown accesses go through step_one.
    fn sleeping_dma_register(&mut self, address: u32) -> Option<u32> {
        match decode_mmio(address) {
            MmioRegion::Dma { offset, .. } => Some(self.dma.read_reg(offset)),
            // §4.6.1. TIMELR captures TIMEHR at the granted tick.
            MmioRegion::Timer { offset, .. } => {
                Some(self.periph.timer.read(self.current_tick, offset))
            }
            MmioRegion::Adc { offset, .. } if offset != 0xc => Some(self.periph.adc.read(offset)),
            MmioRegion::Pio { index, offset, .. } if !(0x20..=0x2c).contains(&offset) => {
                let pio = if index == 0 {
                    &self.periph.pio0
                } else {
                    &self.periph.pio1
                };
                Some(pio.read_reg(offset))
            }
            MmioRegion::I2c { offset, .. }
                if offset != IC_DATA_CMD && !i2c_offset_has_read_side_effect(offset) =>
            {
                self.debug_read_peripheral(address)
            }
            MmioRegion::Uart { offset, .. } if offset != 0 => {
                self.periph.refresh_uart_clock_if_due(self.current_tick.0);
                self.debug_read_peripheral(address)
            }
            MmioRegion::Pwm { offset, .. } => {
                self.periph.pwm.sync_lazy(self.current_tick.0);
                Some(self.periph.pwm.read(offset))
            }
            MmioRegion::Other {
                addr: 0x4000_0000..=0x4006_ffff,
                ..
            } if !self.periph.rom_flash => self.debug_read_peripheral(address),
            _ => None,
        }
    }

    // RP2040 §2.5.3, §3.2. FIFO changes affect the next grant.
    // Preserve pad overrides and both SM blocks' common input sample.
    fn sleeping_pio(
        &mut self,
        next: &mut u64,
        blocked: &mut u32,
        quiet: Option<&QuietGpioResolve>,
    ) {
        self.finish_idle_pio(self.current_tick);
        self.step_due_pio();
        if let Some(quiet) = quiet {
            let p = &mut self.periph;
            resolve_sources(
                p,
                &mut self.resolved_gpio,
                &mut self.profile,
                quiet.sources(p),
            );
            p.sio.gpio.set_input(gpio_pin_level_of(&self.resolved_gpio));
            self.effects.gpio_dirty = false;
        } else {
            self.settle_gpio();
        }
        #[cfg(test)]
        shadow::compare(self, Tick(self.current_tick.0 + 1));
        let p = &self.periph;
        let a = p.pio0.next_due_or_max();
        let b = p.pio1.next_due_or_max();
        *next = if quiet.is_none() || a == b {
            a.min(b)
        } else if a < b {
            p.pio0.next_before_pio_write().min(b)
        } else {
            p.pio1.next_before_pio_write().min(a)
        };

        // §2.5.3. The SM can only consume TX or produce RX. Both
        // changes assert requests. With no blocked channel, arbitration
        // already checks every paced contender.
        if *blocked == 0 {
            return;
        }
        *blocked = self
            .dma
            .waiting_for_dreq(|n| dreq_asserted(&self.periph, n))
            .expect("DMA timers excluded at window entry");
    }

    // §2.5.3. Local grants cannot write a FIFO or PIO configuration.
    // Catch up before a different SM samples, or before leaving the window.
    #[inline]
    fn finish_idle_pio(&mut self, end: Tick) {
        if pio_next_due(&self.periph) < end.0 {
            self.advance_idle_pio(end);
        }
    }

    fn advance_idle_pio(&mut self, end: Tick) {
        let p = &mut self.periph;
        let levels = gpio_pin_level_of(&self.resolved_gpio);
        let pins = p.peripheral_input(levels);
        let block = if p.pio0.next_due_or_max() < end.0 {
            &mut p.pio0
        } else {
            &mut p.pio1
        };
        let cycles = block.advance_idle_clock(end, pins);
        self.profile.add_gpio_resolves(cycles);
        // The driven levels stay fixed. Retained input bits under driven
        // pins can still reflect the preceding edge until the first idle cycle.
        self.resolved_gpio
            .set_input(p.io_bank0.pads.floating(levels.into()) as u32);
    }

    fn escape_sleeping_dma(&mut self) {
        self.batch_exits += 1;
        self.batch_dma_escaped = true;
        self.step_one();
    }

    fn dma_access(
        &mut self,
        address: u32,
        width: u32,
        write: Option<u32>,
    ) -> Result<u32, Option<String>> {
        if address >= 0xd000_0000 {
            return Err(None);
        }
        let mut bus = SystemBus {
            bus: &mut self.bus,
            nvic: self.core0.as_parts_mut().1,
            ipsr: [0; 2],
            core_id: if address >> 28 == 1 { 2 } else { 0 },
            periph: &mut self.periph,
            dma: &mut self.dma,
            current_tick: self.current_tick,
            // The bus counters cover the CPU only.
            profile: &mut ProfileCounters::new(),
            effects: &mut self.effects,
        };
        let ctx = &MasterId::Dma;
        let result = match write {
            None => match width {
                1 => bus.read8(ctx, address).map(u32::from),
                2 => bus.read16(ctx, address).map(u32::from),
                _ => bus.read32(ctx, address),
            },
            Some(v) => match width {
                1 => bus.write8(ctx, address, v as u8),
                2 => bus.write16(ctx, address, v as u16),
                _ => bus.write32(ctx, address, v),
            }
            .map(|_| 0),
        }
        .ok();
        result.map(Ok).unwrap_or_else(|| {
            mimop_rp_common::lenient_mmio::dma_miss(
                crate::silicon_map::slave_for_address,
                self.lenient_mmio.as_deref_mut(),
                address,
                width,
                write,
                self.current_tick.0,
            )
        })
    }
    pub(super) fn step_dma(&mut self) -> DmaStepOutcome {
        use mimop::fault::DmaBusErrorKind;
        self.dma.sample_timers(self.current_tick);
        let Some((ch, t)) = self
            .dma
            .peek_transfer_with(|n| dreq_asserted(&self.periph, n))
        else {
            self.dma.settle();
            return Default::default();
        };
        if (self.bus.attention() & 32 != 0 && self.periph.qspi.resume[2] > self.current_tick.0)
            || ((matches!(t.read_addr >> 24, 0x10..=0x13) || t.read_addr == 0x14000004)
                && self.periph.qspi.flushing(self.current_tick.0))
            || self.bus.dma_blocked(t.read_addr, t.write_addr)
        {
            self.profile.inc_dma_stalls();
            self.dma.settle();
            return DmaStepOutcome {
                stalled: true,
                ..Default::default()
            };
        }
        let local = dma_transfer_stays_local(&self.bus, &self.periph, &self.dma, ch, &t);
        // RP2350 §12.6.1 contrasts RP2040 completion at the start of the
        // data phase. Only writes to the controller can observe that order.
        let own = matches!(decode_mmio(t.write_addr), MmioRegion::Dma { .. });
        let result = self
            .dma_access(t.read_addr, t.data_size, None)
            .map_err(|e| (DmaBusErrorKind::Read, e))
            .and_then(|v| {
                let v = self.dma.process_data(ch, v);
                if own {
                    self.dma.commit_transfer(ch);
                }
                self.dma_access(t.write_addr, t.data_size, Some(v))
                    .map_err(|e| (DmaBusErrorKind::Write, e))
            });
        if let Err((kind, reason)) = result {
            if let Some(reason) = reason {
                self.halted = true;
                self.halt_reason = Some(reason);
            } else {
                self.dma
                    .inject_bus_error(ch as u8, kind)
                    .expect("active DMA channel");
                self.dma.settle();
            }
            return Default::default();
        }

        if !own {
            self.dma.commit_transfer(ch);
        }
        self.dma.settle();
        DmaStepOutcome {
            transferred: true,
            escape: !local || self.bus.is_code_dirty() || self.dma.ints0() | self.dma.ints1() != 0,
            stalled: false,
        }
    }
}
#[cfg(test)]
pub(super) struct Port<'a>(&'a mut Rp2040System);
#[cfg(test)]
impl Rp2040System {
    pub(super) fn make_dma_bus(&mut self) -> Port<'_> {
        Port(self)
    }
}
#[cfg(test)]
impl Port<'_> {
    pub(super) fn read32(&mut self, a: u32) -> Option<u32> {
        self.0.dma_access(a, 4, None).ok()
    }
    pub(super) fn write32(&mut self, a: u32, v: u32) -> bool {
        self.0.dma_access(a, 4, Some(v)).is_ok()
    }
    pub(super) fn write16(&mut self, a: u32, v: u16) -> bool {
        self.0.dma_access(a, 2, Some(v.into())).is_ok()
    }
    pub(super) fn write8(&mut self, a: u32, v: u8) -> bool {
        self.0.dma_access(a, 1, Some(v.into())).is_ok()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    type System = Rp2040System;
    const RAM: u32 = 0x2000_0100;
    fn beat(sys: &mut System, read: u32, write: u32, size: u32) {
        for (offset, value) in [
            (0, read),
            (4, write),
            (8, 1),
            (12, 1 | (size << 2) | (63 << 15)),
        ] {
            sys.dma.write_reg(offset, value, WriteKind::Normal);
        }
        sys.step_dma();
    }
    // RP2040 §2.1.4. Resume a byte stream while PWM writes are in flight.
    #[test]
    fn narrow_dma_pwm_replay() {
        for (offset, expected) in [(0, 0xabab_abab)] {
            use mimop::state::SaveState;
            let mut reference = System::new();
            reference.bus.sram_mut().load(0x20000000, &[0xfe, 0xe7]);
            reference.core0.cpu.pc = 0x20000000;
            let mut seed = 73u32;
            let data = std::array::from_fn::<_, 32, _>(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            });
            reference.bus.sram_mut().load(RAM, &data);
            reference.bus.sram_mut().load(RAM + 31, &[0xab]);
            for (off, v) in [
                (0, RAM),
                (4, 0x4005_000c + offset),
                (8, 32),
                (12, 17 | (63 << 15)),
            ] {
                reference.dma.write_reg(off, v, WriteKind::Normal);
            }
            let mut fast = System::new();
            fast.restore_state(&reference.save_state().unwrap())
                .unwrap();
            let mut limit = 0;
            for byte in data {
                limit += 1 + u64::from(byte % 7);
                while reference.current_tick.0 < limit {
                    reference.step_one();
                    assert!(!reference.is_halted());
                }
                fast.run_until(Tick(limit));
                let state = fast.save_state().unwrap();
                assert!(state == reference.save_state().unwrap(), "tick {limit}");
                fast.restore_state(&state).unwrap();
                if limit >= 32 {
                    break;
                }
            }
            assert_eq!(fast.make_dma_bus().read32(0x4005_000c), Some(expected));
        }
    }

    #[test]
    fn dma_split_execution() {
        use mimop::state::SaveState;
        let mut reference = System::new();
        reference.bus.sram_mut().load(0x20000000, &[0xfe, 0xe7]);
        reference.core0.cpu.pc = 0x20000000;
        for (off, v) in [
            (0x420, 0x20005),
            (0x434, 1 | (15 << 5)),
            (0, RAM),
            (4, RAM + 0x40),
            (8, 18),
            (
                12,
                1 | 8 | 16 | (59 << 15) | (3 << (15 - 9)) | (6 << (15 + 6)),
            ),
            (64, RAM),
            (68, RAM + 0x80),
            (72, 10),
            (76, 3 | 8 | (63 << 15) | (1 << (15 - 4))),
        ] {
            reference.dma.write_reg(off, v, WriteKind::Normal);
        }
        reference
            .bus
            .sram_mut()
            .load(RAM, &[1, 2, 3, 4, 5, 6, 7, 8]);
        let mut fast = System::new();
        fast.restore_state(&reference.save_state().unwrap())
            .unwrap();
        for limit in [1, 7, 16, 31, 64] {
            while reference.current_tick.0 < limit {
                reference.step_one();
                assert!(!reference.is_halted());
            }
            fast.run_until(Tick(limit));
            assert_eq!(
                fast.dma.read_reg(0x434 + 4),
                reference.dma.read_reg(0x434 + 4)
            );
            assert!(
                fast.save_state().unwrap() == reference.save_state().unwrap(),
                "split {limit}"
            );
        }
        assert_ne!(fast.dma.read_reg(0x434 + 4), 0);
    }
    #[test]
    fn last_write_retrigger() {
        let mut sys = System::new();
        sys.bus.write32(&MasterId::Dma, RAM, 2).unwrap();
        beat(&mut sys, RAM, 0x5000_001c, 2);
        assert!(sys.dma.channel_snapshot(0).busy);
        assert_eq!(sys.dma.read_reg(8), 2);
        assert_eq!(sys.dma.read_reg(0x804), 2);
    }
    #[test]
    fn failed_read_never_writes() {
        for bad in [0xd000_0000, 0xe000_e010, 0x6000_0000] {
            let mut sys = System::new();
            sys.bus.write32(&MasterId::Dma, RAM, 123).unwrap();
            beat(&mut sys, bad, RAM, 2);
            assert_eq!(sys.bus.read32(&MasterId::Dma, RAM).unwrap(), 123);
            assert_ne!(sys.dma.read_reg(12) & (1 << 30), 0);
            beat(&mut sys, RAM, bad, 2);
            assert_ne!(sys.dma.read_reg(12) & (1 << 29), 0);
            assert!(!sys.is_halted());
        }
    }
    #[test]
    fn missing_slave_model_obeys_policy() {
        let mut sys = System::new();
        beat(&mut sys, 0x4006_c000, RAM, 2);
        assert!(sys.halt_reason().unwrap().contains("TBMAN"));
        let mut sys = System::new();
        sys.set_mmio_policy(MmioPolicy::Lenient);
        beat(&mut sys, 0x4006_c000, RAM, 2);
        assert!(!sys.is_halted());
        assert_eq!(sys.lenient_mmio_warning_count(), 1);
    }

    #[test]
    fn dma_register_aliases_and_lanes() {
        let mut sys = System::new();
        for (alias, val, want) in [(0, 3, 3), (0x1000, 5, 6), (0x2000, 1, 7), (0x3000, 4, 3)] {
            sys.bus.write32(&MasterId::Dma, RAM, val).unwrap();
            beat(&mut sys, RAM, 0x5000_0040 + alias, 2);
            assert_eq!(sys.dma.read_reg(0x40), want);
        }
        beat(&mut sys, RAM, 0x5000_0041, 0);
        assert_eq!(sys.dma.read_reg(0x40), 0x0404_0404);
        beat(&mut sys, 0x5000_1040, RAM, 2);
        assert_eq!(sys.bus.read32(&MasterId::Dma, RAM).unwrap(), 0x0404_0404);
    }
}
