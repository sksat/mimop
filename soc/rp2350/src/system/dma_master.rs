use super::*;

// §10.7.3. Unprivileged permission also requires its privileged bit.
pub(super) fn minimum(p: &Peripherals, n: u8) -> u8 {
    let off = match n {
        0..=23 => 0x4c + 4 * u32::from(n / 8),
        24..=27 => 0x90 + 4 * u32::from((n - 24) / 2),
        28..=31 => 0xa0 + 4 * u32::from((n - 28) / 2),
        32..=43 => 0x8c,
        44..=47 => 0x84 + 4 * u32::from((n - 44) / 2),
        48 => 0x7c,
        49 => 0xe8,
        50 | 51 => 0xe4,
        52 => 0x80,
        53 => 0x58,
        54 => 0xb8,
        _ => return 3,
    };
    let v = p.sysctrl.rom.accessctrl.read(off);
    ((v & 10) | (v & (v >> 1) & 5) | 8).trailing_zeros() as u8
}

impl Rp2350System {
    fn dma_access(
        &mut self,
        ch: usize,
        address: u32,
        width: u32,
        write: Option<u32>,
    ) -> Result<u32, Option<String>> {
        if self.periph.sysctrl.clocks.blocked(address)
            || self
                .periph
                .sysctrl
                .crossing_stopped(io_address(address), self.current_tick.0)
            || address >= 0xd000_0000
            || !self.dma.mpu_allows(ch, address)
        {
            return Err(None);
        }
        let access = &self.periph.sysctrl.rom.accessctrl;
        let level = self.dma.level(ch);
        let required = 0x40 | [3, 2, 12, 8][level as usize];
        let permission = if address < 0x8000 {
            Some(0x14)
        } else {
            riscv::permission_register(address)
        };
        if permission.is_some_and(|off| access.read(off) & required != required)
            || level < 2 && riscv::always_secure(address)
            || (0x4006_0000..0x4006_8000).contains(&address)
                && write.is_some()
                && access.read(0) & 4 != 0
        {
            return Err(None);
        }
        if address >> 28 == 1
            && let Some(q) = self.periph.qmi.as_mut()
        {
            self.periph.sysctrl.busctrl.access(
                self.current_tick.0,
                if write.is_some() { 3 } else { 2 },
                address,
            );
            q.begin_access(self.current_tick.0, 2);
            return match width {
                1 => q.transfer_xip::<1>(&mut self.bus, address, write, level < 2),
                2 => q.transfer_xip::<2>(&mut self.bus, address, write, level < 2),
                _ => q.transfer_xip::<4>(&mut self.bus, address, write, level < 2),
            }
            .ok_or(None);
        }
        if let MmioRegion::Dma { offset, write_kind } = decode_mmio(address) {
            let off = offset & !3;
            if !self.dma.register_allowed(off, level, write.is_some()) {
                return Err(None);
            }
            let shift = (offset & 3) * 8;
            let mask = u32::MAX >> (32 - 8 * width);
            if let Some(v) = write {
                self.dma.register_write(
                    off,
                    level,
                    io_data(address, v, width),
                    write_kind,
                    self.current_tick,
                );
                return Ok(0);
            }
            let old = self.dma.register_read(off, level);
            return Ok((old >> shift) & mask);
        }
        let mut effects = BusEffects {
            dma_master: Some(if write.is_some() { 3 } else { 2 }),
            nonsecure: level < 2,
            ..Default::default()
        };
        // Only the DMA master may clear reservations for this write.
        let mut bus = SystemBus {
            bus: &mut self.bus,
            periph: &mut self.periph,
            dma: &mut self.dma,
            monitor: &mut GlobalMonitor::new(),
            tick: if matches!(decode_mmio(address), MmioRegion::Pwm { .. }) {
                Tick(self.current_tick.0.saturating_sub(1))
            } else {
                self.current_tick
            },
            local: CoreBusBinding {
                nvic: &mut self.nvic0,
                scs: &mut self.scs0,
                irq_mask: Default::default(),
                core_id: 0,
                arm_privileged: None,
            },
            effects: &mut effects,
        };
        let ctx = &();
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
        };
        if matches!(result, Err(BusError::Refused { .. })) {
            return Err(None);
        }
        let result = result.ok();
        // A TX FIFO push cannot change the pads before the next PIO slot.
        // Match the inline FIFO route even if other pad changes are pending.
        if effects.gpio_dirty
            && !matches!(
                decode_mmio(address),
                MmioRegion::Pio {
                    offset: 0x10..=0x1f,
                    ..
                }
            )
        {
            self.gpio_dirty = true;
        }
        self.handle_deferred_side_effects(0, effects.deferred, false);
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
    /// The bridge has accepted a transfer that it cannot finish. The channel keeps it
    /// until the timeout, whatever its request does meanwhile.
    fn stall_dma_apb(&mut self, ch: usize, write: bool) {
        let clocks = &mut self.periph.sysctrl.clocks;
        clocks.stall_apb(self.current_tick.0);
        clocks.wait_apb(2);
        clocks.apb.dma = Some((ch as u8, write));
    }
    pub(super) fn step_dma(&mut self) -> DmaStepOutcome {
        use mimop::fault::DmaBusErrorKind;
        if self.periph.sysctrl.busctrl.stalled(2, self.current_tick.0)
            || self.periph.sysctrl.clocks.waits_apb(2, self.current_tick.0)
        {
            return Default::default();
        }
        if let Some((ch, write)) = self.periph.sysctrl.clocks.apb.dma.take() {
            let kind = if write {
                DmaBusErrorKind::Write
            } else {
                DmaBusErrorKind::Read
            };
            // An aborted channel has no transfer left.
            let _ = self.dma.inject_bus_error(ch, kind);
            self.dma.settle();
            return Default::default();
        }
        if let Some(q) = &self.periph.qmi
            && q.stalled(2, self.current_tick.0)
        {
            self.periph
                .sysctrl
                .busctrl
                .xip_wait(self.current_tick.0, q.waiting_bank(2));
            return Default::default();
        }
        // Use the same round-robin cursor as the inline loop for ordinary SP channels.
        let next = if self.dma.can_inline() {
            self.dma.peek_inline(|n| {
                self.periph.sysctrl.clocks.off & gate::dreq_endpoint(n) == 0
                    && dreq_asserted(&self.periph, n)
            })
        } else {
            self.periph.sysctrl.rom.sha.sync(self.current_tick.0);
            self.dma.sample_timers(self.current_tick);
            self.dma.select_with_level(
                |n| minimum(&self.periph, n),
                |n| {
                    self.periph.sysctrl.clocks.off & gate::dreq_endpoint(n) == 0
                        && dreq_asserted(&self.periph, n)
                },
            )
        };
        let Some((ch, t)) = next else {
            self.dma.settle();
            return Default::default();
        };

        let now = self.current_tick.0;
        let s = &mut self.periph.sysctrl;
        let ends = [t.read_addr, t.write_addr].map(io_address);
        if s.clocks.apb.busy > now && ends.iter().any(|a| a >> 28 == 4) {
            s.clocks.wait_apb(2);
            return Default::default();
        }
        let [read_stalls, write_stalls] = ends.map(|a| s.crossing_stopped(a, now));
        if read_stalls {
            self.stall_dma_apb(ch, false);
            return Default::default();
        }
        let local = dma_transfer_stays_local(&self.bus, &self.periph, &self.dma, ch, &t);
        let result = self
            .dma_access(ch, t.read_addr, t.data_size, None)
            .map_err(|e| (DmaBusErrorKind::Read, e))
            .and_then(|v| {
                let v = self.dma.process_data(ch, v);
                if write_stalls {
                    return Ok(None);
                }
                self.dma_access(ch, t.write_addr, t.data_size, Some(v))
                    .map(Some)
                    .map_err(|e| (DmaBusErrorKind::Write, e))
            });
        if let Ok(None) = result {
            self.stall_dma_apb(ch, true);
            return Default::default();
        }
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
        let lost = self
            .global_monitor
            .observe_write(Master::Dma, t.write_addr, t.data_size);
        self.wake_after_losses(lost);
        self.dma.commit_transfer(ch);
        self.dma.settle();
        DmaStepOutcome {
            transferred: true,
            escape: !local
                || self.dma.ints2() | self.dma.ints3() != 0
                || self.dma.ints0() | self.dma.ints1() != 0,
        }
    }
}
#[cfg(test)]
pub(super) struct Port<'a>(pub(super) &'a mut Rp2350System);
#[cfg(test)]
impl Rp2350System {
    pub(super) fn make_dma_bus(&mut self) -> Port<'_> {
        Port(self)
    }
}
#[cfg(test)]
impl Port<'_> {
    pub(super) fn read8(&mut self, a: u32) -> Option<u8> {
        self.0.dma_access(0, a, 1, None).ok().map(|v| v as u8)
    }
    pub(super) fn read16(&mut self, a: u32) -> Option<u16> {
        self.0.dma_access(0, a, 2, None).ok().map(|v| v as u16)
    }
    pub(super) fn read32(&mut self, a: u32) -> Option<u32> {
        self.0.dma_access(0, a, 4, None).ok()
    }
    pub(super) fn write32(&mut self, a: u32, v: u32) -> bool {
        self.0.dma_access(0, a, 4, Some(v)).is_ok()
    }
    pub(super) fn write16(&mut self, a: u32, v: u16) -> bool {
        self.0.dma_access(0, a, 2, Some(v.into())).is_ok()
    }
    pub(super) fn write8(&mut self, a: u32, v: u8) -> bool {
        self.0.dma_access(0, a, 1, Some(v.into())).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    type System = Rp2350System;
    const RAM: u32 = 0x2000_0100;
    /// RP2350 §4.4 XIP_CTRL and §10.7 ACCESSCTRL. DMA channel 0 is Non-secure privileged.
    #[test]
    fn nonsecure_xip_windows() {
        let mut s = System::new();
        s.dma.write_reg(0x480, 1, WriteKind::Normal);
        assert_eq!(s.dma.level(0), 1);
        s.periph
            .sysctrl
            .rom
            .accessctrl
            .write(0x18, 0xacce_00ff, WriteKind::Normal);
        s.bus.xip_mut().load(0x10000000, &42u32.to_le_bytes());
        assert_eq!(s.dma_access(0, 0x14000000, 4, None), Ok(42));
        assert!(s.dma_access(0, 0x1c000000, 4, None).is_err());
        assert!(s.dma_access(0, 0x18000007, 1, Some(0)).is_err());
        let q = s.periph.qmi.as_mut().unwrap();
        q.write_xip_ctrl_mapped(&mut s.bus, 0, 0x223);
        q.maintain(&mut s.bus, 0x18000007);
        assert_eq!(s.dma_access(0, 0x10000000, 4, None), Ok(42));
        assert!(s.dma_access(0, 0x14000000, 4, None).is_err());
        assert_eq!(s.dma_access(0, 0x1c000000, 4, None), Ok(42));
        s.periph
            .sysctrl
            .rom
            .accessctrl
            .write(0x18, 0xacce_00fc, WriteKind::Normal);
        assert!(s.dma_access(0, 0x10000000, 4, None).is_err());
    }
    fn beat(sys: &mut System, read: u32, write: u32, size: u32) {
        for (offset, value) in [
            (0, read),
            (4, write),
            (8, 1),
            (12, 1 | (size << 2) | (63 << 17)),
        ] {
            sys.dma.write_reg(offset, value, WriteKind::Normal);
        }
        sys.step_dma();
    }
    #[test]
    fn direct_qmi_dma_roundtrip() {
        let mut sys = System::new();
        sys.periph
            .sysctrl
            .rom
            .accessctrl
            .write(0xe4, 0xacce_00fc, WriteKind::Normal);
        sys.bus.write32(&(), RAM, 5).unwrap();
        beat(&mut sys, RAM, crate::qmi::BASE, 2);
        assert!(!sys.is_halted());
        assert!(
            sys.periph.qmi.as_ref().unwrap().cs0_asserted(),
            "ctrl={:x} access={:x}",
            sys.dma.read_reg(12),
            sys.periph.sysctrl.rom.accessctrl.read(0xe4)
        );
        sys.bus.write32(&(), RAM, 0).unwrap();
        beat(&mut sys, crate::qmi::BASE, RAM, 2);
        assert_eq!(sys.bus.read32(&(), RAM).unwrap() & 5, 5);
        let state = sys.to_state().unwrap();
        let mut sys = System::from_state(state).unwrap();
        assert!(sys.periph.qmi.as_ref().unwrap().cs0_asserted());
        sys.bus.write32(&(), RAM, 0).unwrap();
        beat(&mut sys, RAM, crate::qmi::BASE, 2);
        assert!(!sys.periph.qmi.as_ref().unwrap().direct_enabled());
    }
    // RP2350 §2.1.5. Resume a byte stream while PWM writes are in flight.
    #[test]
    fn narrow_dma_pwm_replay() {
        for (offset, expected) in [(0, 0xabab_abab), (0x4000, 0xab), (0x4001, 0xab00)] {
            use mimop::state::SaveState;
            let mut reference = System::new();
            reference.bus.sram_mut().load(0x20000000, &[0xfe, 0xe7]);
            let CpuCore::Arm(cpu) = &mut reference.core0 else {
                unreachable!()
            };
            cpu.reg.set_pc(0x20000000);
            let mut seed = 73u32;
            let data = std::array::from_fn::<_, 32, _>(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as u8
            });
            reference.bus.sram_mut().load(RAM, &data);
            reference.bus.sram_mut().load(RAM + 31, &[0xab]);
            for (off, v) in [
                (0, RAM),
                (4, 0x400a_800c + offset),
                (8, 32),
                (12, 17 | (63 << 17)),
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
            assert_eq!(fast.make_dma_bus().read32(0x400a_800c), Some(expected));
        }
    }

    #[test]
    fn dma_split_execution() {
        use mimop::state::SaveState;
        let mut reference = System::new();
        reference.bus.sram_mut().load(0x20000000, &[0xfe, 0xe7]);
        let CpuCore::Arm(cpu) = &mut reference.core0 else {
            unreachable!()
        };
        cpu.reg.set_pc(0x20000000);
        for (off, v) in [
            (0x440, 0x20005),
            (0x454, 1 | (15 << 5)),
            (0, RAM),
            (4, RAM + 0x40),
            (8, 18),
            (
                12,
                1 | 8 | 16 | (59 << 17) | (3 << (17 - 9)) | (6 << (17 + 6)),
            ),
            (64, RAM),
            (68, RAM + 0x80),
            (72, 10),
            (76, 3 | 8 | (63 << 17) | (1 << (17 - 4))),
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
                fast.dma.read_reg(0x454 + 4),
                reference.dma.read_reg(0x454 + 4)
            );
            assert!(
                fast.save_state().unwrap() == reference.save_state().unwrap(),
                "split {limit}"
            );
        }
        assert_ne!(fast.dma.read_reg(0x454 + 4), 0);
    }
    #[test]
    fn last_write_retrigger() {
        let mut sys = System::new();
        sys.bus.write32(&(), RAM, 2).unwrap();
        beat(&mut sys, RAM, 0x5000_001c, 2);
        assert!(!sys.dma.channel_snapshot(0).busy);
        assert_eq!(sys.dma.read_reg(8), 0);
        assert_eq!(sys.dma.read_reg(0x804), 2);
    }
    #[test]
    fn failed_read_never_writes() {
        for bad in [0xd000_0000, 0xe000_e010, 0x6000_0000] {
            let mut sys = System::new();
            sys.bus.write32(&(), RAM, 123).unwrap();
            beat(&mut sys, bad, RAM, 2);
            assert_eq!(sys.bus.read32(&(), RAM).unwrap(), 123);
            assert_ne!(sys.dma.read_reg(12) & (1 << 30), 0);
            beat(&mut sys, RAM, bad, 2);
            assert_ne!(sys.dma.read_reg(12) & (1 << 29), 0);
            assert!(!sys.is_halted());
        }
    }
    #[test]
    fn missing_slave_model_obeys_policy() {
        let mut sys = System::new();
        beat(&mut sys, 0x4016_0100, RAM, 2);
        assert!(sys.halt_reason().unwrap().contains("TBMAN"));
        let mut sys = System::new();
        sys.set_mmio_policy(MmioPolicy::Lenient);
        beat(&mut sys, 0x4016_0100, RAM, 2);
        assert!(!sys.is_halted());
        assert_eq!(sys.lenient_mmio_warning_count(), 1);
    }

    #[test]
    fn dma_register_aliases_and_lanes() {
        let mut sys = System::new();
        for (alias, val, want) in [(0, 3, 3), (0x1000, 5, 6), (0x2000, 1, 7), (0x3000, 4, 3)] {
            sys.bus.write32(&(), RAM, val).unwrap();
            beat(&mut sys, RAM, 0x5000_0040 + alias, 2);
            assert_eq!(sys.dma.read_reg(0x40), want);
        }
        beat(&mut sys, RAM, 0x5000_0041, 0);
        assert_eq!(sys.dma.read_reg(0x40), 0x0404_0404);
        beat(&mut sys, 0x5000_1040, RAM, 2);
        assert_eq!(sys.bus.read32(&(), RAM).unwrap(), 0x0404_0404);
    }

    // §12.6.6.3. A denied write must leave the destination unchanged.
    #[test]
    fn mpu_and_accessctrl_check_each_beat() {
        for (addr, error) in [(RAM, 30), (RAM + 32, 29)] {
            let mut s = System::new();
            for (off, v) in [(0x504, addr), (0x508, addr | 7), (0x480, 2)] {
                assert!(s.make_dma_bus().write32(0x50000000 + off, v));
            }
            s.bus.write32(&(), RAM, 42).unwrap();
            beat(&mut s, RAM, RAM + 32, 2);
            assert_ne!(s.dma.read_reg(12) & (1 << error), 0);
            assert_eq!(s.bus.read32(&(), RAM + 32).unwrap(), 0);
        }
        let mut s = System::new();
        s.dma.write_reg(0x480, 1, WriteKind::Normal);
        s.periph
            .sysctrl
            .rom
            .accessctrl
            .write(0x1c, 0xacce_00fc, WriteKind::Normal);
        beat(&mut s, RAM, RAM + 4, 2);
        assert_ne!(s.dma.read_reg(12) & (1 << 30), 0);
    }

    #[test]
    fn denied_sram_is_a_bus_error() {
        let mut sys = System::new();
        sys.periph
            .sysctrl
            .rom
            .accessctrl
            .write(0x1c, 0xacce_00bf, WriteKind::Normal);
        beat(&mut sys, RAM, RAM + 4, 2);
        assert_ne!(sys.dma.read_reg(12) & (1 << 30), 0);
    }

    // §10.6.2.3 and §10.9.3. No ACCESSCTRL register opens these blocks.
    #[test]
    fn always_secure_blocks_need_a_secure_channel() {
        for address in [0x400e_0000, 0x4015_8000] {
            for (level, error) in [(0, true), (1, true), (2, false), (3, false)] {
                let mut s = System::new();
                s.dma.write_reg(0x480, level, WriteKind::Normal);
                beat(&mut s, address, RAM, 2);
                assert_eq!(
                    s.dma.read_reg(12) & (1 << 30) != 0,
                    error,
                    "{address:#x} at level {level}"
                );
            }
        }
    }
}

#[cfg(test)]
mod requests {
    use super::*;
    // RP2350 §12.6.4.1, UARTDMACR and §10.7.3.
    #[test]
    fn uart_gate() {
        let mut s = Rp2350System::new();
        assert!(!dreq_asserted(&s.periph, 28));
        s.periph.uart0.write(0x48, 2);
        assert!(dreq_asserted(&s.periph, 28));
    }
    // RP2350 §§3.5.7.2–3, tables 97–98 and §10.6.2.
    #[test]
    fn trace_fifo_dma_resume() {
        let mut s = Rp2350System::new();
        let base = 0x50700000;
        let ram = 0x20000100;
        assert_eq!(s.probe_read(base, &mut [0; 4]), 4);
        s.sample_trace(false, 42);
        assert!(!dreq_asserted(&s.periph, 53));
        s.probe_write(base, &0u32.to_le_bytes());
        s.sample_trace(true, 1);
        for v in 0..9 {
            s.sample_trace(false, v)
        }
        let mut word = [0; 4];
        s.probe_read(base, &mut word);
        assert_eq!(u32::from_le_bytes(word), 2);
        s.probe_write(base, &2u32.to_le_bytes());
        s.probe_read(base, &mut word);
        assert_eq!(u32::from_le_bytes(word), 0);
        s.periph
            .sysctrl
            .rom
            .accessctrl
            .write(0x58, 0xacce00fc, WriteKind::Normal);
        for (off, v) in [(0, base + 4), (4, ram), (8, 8), (12, 9 | 64 | (53 << 17))] {
            s.dma.write_reg(off, v, WriteKind::Normal);
        }
        s.step_dma();
        let mut s = Rp2350System::from_state(s.to_state().unwrap()).unwrap();
        for _ in 1..8 {
            s.step_dma();
        }
        for i in 0..8 {
            assert_eq!(s.bus.read32(&(), ram + i * 4).unwrap(), i);
        }
        assert!(!dreq_asserted(&s.periph, 53));
        s.sample_trace(true, 4);
        assert!(dreq_asserted(&s.periph, 53));
        s.probe_write(base, &1u32.to_le_bytes());
        assert!(!dreq_asserted(&s.periph, 53));
    }
    // RP2350 §12.6.4.1, XIP_AUX.STREAM and XIP.STREAM_CTR.
    #[test]
    fn xip_stream_stops_at_empty() {
        let mut s = Rp2350System::new();
        let ram = 0x2000_0100;
        s.bus.xip_mut().as_mut_slice()[..8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
        s.periph
            .qmi
            .as_mut()
            .unwrap()
            .write_xip_ctrl_mapped(&mut s.bus, 0x18, 2);
        for (off, v) in [
            (0, 0x5050_0000),
            (4, ram),
            (8, 3),
            (12, 9 | 64 | (49 << 17)),
        ] {
            s.dma.write_reg(off, v, WriteKind::Normal);
        }
        s.step_dma();
        let mut s = Rp2350System::from_state(s.to_state().unwrap()).unwrap();
        s.step_dma();
        s.step_dma();
        assert_eq!(s.dma.remaining(0), 1);
        assert_eq!(s.bus.read32(&(), ram).unwrap(), 0x04030201);
        assert_eq!(s.bus.read32(&(), ram + 4).unwrap(), 0x08070605);
        assert!(!dreq_asserted(&s.periph, 49));
    }

    // RP2350 §12.13.4. DMA_SIZE selects a complete 64-byte block.
    #[test]
    fn sha_block_boundary() {
        for size in 0..=2 {
            let mut s = Rp2350System::new();
            let ram = 0x2000_0100;
            let base = 0x400f_8000;
            s.bus.sram_mut().load(ram, &[0x80]);
            let count = 64 >> size;
            assert!(s.make_dma_bus().write32(base, 0x1001 | (size << 8)));
            for (off, v) in [
                (0, ram),
                (4, base + 4),
                (8, count + 1),
                (12, 17 | (size << 2) | (54 << 17)),
            ] {
                s.dma.write_reg(off, v, WriteKind::Normal);
            }
            for tick in 1..=count {
                s.current_tick = Tick(tick.into());
                assert!(s.step_dma().transferred);
            }
            s.current_tick.0 += 56;
            assert!(!s.step_dma().transferred);
            s.current_tick.0 += 1;
            assert_eq!(s.make_dma_bus().read32(base + 8), Some(0xe3b0c442));
            assert!(s.step_dma().transferred);
            assert!(!s.dma.channel_snapshot(0).busy);
        }
    }
}
