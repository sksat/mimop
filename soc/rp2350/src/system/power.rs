use super::*;
impl Rp2350System {
    // The two SRAM domains leave at most one contiguous bus mapping.
    pub(super) fn powered_ram(&self) -> (u32, usize) {
        let state = self.periph.sysctrl.rom.powman.read(0x38);
        let lo = if state & 2 == 0 { 0x40000 } else { 0 };
        let hi = if state & 1 == 0 {
            RP2350_MEMORY_MAP.sram_size - 0x40000
        } else {
            0
        };
        (0x20040000 - lo as u32, lo + hi)
    }
    fn switch_ram(&mut self) {
        let (base, size) = self.powered_ram();
        let old = self.bus.sram();
        if (old.base(), old.size()) == (base, size) {
            return;
        }
        let mut new = mimop_rp_common::memory::FlatMemory::new(base, size, false);
        let first = base.max(old.base());
        let end = (base + size as u32).min(old.base() + old.size() as u32);
        if first < end {
            new.load(
                first,
                &old.as_slice()[(first - old.base()) as usize..(end - old.base()) as usize],
            );
        }
        *self.bus.sram_mut() = new;
        self.decode_cache = DecodeCache::new();
        self.clear_block_cache();
        self.global_monitor.clear_core(0);
        self.global_monitor.clear_core(1);
    }
    pub(super) fn wait_power(&mut self, limit: Tick) {
        let p = &mut self.periph.sysctrl.rom.powman;
        if p.wake() == 0 {
            self.current_tick = Tick(limit.0.min(p.deadline()));
            if self.current_tick.0 < p.deadline() {
                return;
            }
            p.advance(self.current_tick.0);
            if p.wake() == 0 {
                return;
            }
        } else {
            self.current_tick = Tick(limit.0.min(self.current_tick.0.saturating_add(1)));
            p.advance(self.current_tick.0);
        }
        let lost = p.read(0x38) & 3;
        let [magic, check, sp, pc] = p.power_up();
        self.periph.sysctrl.xosc.power = mimop_rp_common::Dormant::Running;
        let saved = self.boot_target;
        self.switch_ram();
        let p = &mut self.periph.sysctrl.rom.powman;
        if matches!(self.boot_mode, bootrom::BootMode::DirectElf) {
            let retained = |addr| {
                self.bus.sram().contains(addr) && lost & if addr < 0x20040000 { 2 } else { 1 } == 0
            };
            if magic != 0 && p.read(0xa8) & 1 == 0 {
                let thumb = matches!(self.core0, CpuCore::Arm(_));
                if magic != 0xb007c0d3
                    || check != pc ^ 0x4ff83f2d
                    || pc & 1 != thumb as u32
                    || !retained(pc & !1)
                    || sp & 3 != 0
                    || !self.bus.sram().contains(sp.wrapping_sub(1))
                {
                    self.halted = true;
                    self.halt_reason = Some(format!(
                        "POWMAN BOOT invalid or unpowered entry {pc:#x}, SP {sp:#x}"
                    ));
                    return;
                }
                p.write(0xd0, 0, WriteKind::Normal);
                self.boot_target = Some(image_def::BootTarget {
                    pc: pc & !1,
                    sp,
                    msplim: None,
                    vtor: 0,
                });
            } else if let Some(t) = saved
                && (0x20000000..0x20082000).contains(&t.pc)
                && !retained(t.pc)
            {
                self.halted = true;
                self.halt_reason = Some(format!(
                    "POWMAN DirectElf SRAM entry {:#x} lost power",
                    t.pc
                ));
                return;
            }
        }
        if let Some(store) = &mut self.lenient_mmio {
            store.clear_values();
        }
        if matches!(self.core0, CpuCore::RiscV(_)) {
            let Some(t) = self.boot_target else {
                self.halted = true;
                self.halt_reason = Some("Hazard3 POWMAN ROM reboot unsupported".into());
                return;
            };
            self.apply_reset_domains(0x007ffffe, sysctrl::RESETS_MASK);
            self.core0 = riscv::core(0, &self.errata);
            self.core1 = riscv::core(1, &self.errata);
            self.core1_running = false;
            self.wfi_sleeping = [false; 2];
            self.wfe_sleeping = [false; 2];
            self.global_monitor.clear_core(0);
            self.nvic0 = Nvic::new();
            self.nvic1 = Nvic::new();
            if let CpuCore::RiscV(h) = &mut self.core0 {
                h.set_pc(t.pc);
                h.set_reg(2, t.sp);
            }
        } else {
            self.apply_reset_domains(0x01ffffff, sysctrl::RESETS_MASK);
        }
        self.boot_target = saved;
    }
    #[cold]
    pub(super) fn settle_power(&mut self) {
        let stopped = self.periph.sysctrl.xosc.power.waiting()
            || self.wfi_sleeping[0] && (!self.core1_running || self.wfi_sleeping[1]);
        let p = &mut self.periph.sysctrl.rom.powman;
        p.advance(self.current_tick.0);
        let state = p.read(0x38);
        if stopped
            && state & 0x1000 != 0
            && p.wake() == 0
            && let Some(reason) = p.check_sources(false, true)
        {
            self.halted = true;
            self.halt_reason = Some(format!("STATE {:#x}: {reason}", (state >> 4) & 15));
            return;
        }
        if let Some(off) = p.transition(stopped) {
            self.switch_ram();
            if off & 12 != 0
                && let Some(qmi) = &mut self.periph.qmi
            {
                qmi.cache_maintenance();
            }
            if off & 8 != 0 {
                self.periph.sysctrl.watchdog = Default::default();
                self.periph.sysctrl.psm = Default::default();
                self.apply_reset_domains(0x007ffffe, sysctrl::RESETS_MASK);
                self.periph.sysctrl.xosc.power = mimop_rp_common::Dormant::PowerDown;
            }
        }
        let p = &mut self.periph.sysctrl.rom.powman;
        let irq = p.read(0xec);
        p.irq_changed = false;
        if let CpuCore::RiscV(h) = &mut self.core0 {
            h.set_irq(44, irq & 13 != 0);
            h.set_irq(45, irq & 2 != 0);
        }
        if irq & 13 != 0 {
            self.pend_level_irq(44);
        }
        if irq & 2 != 0 {
            self.pend_level_irq(45);
        }
        self.periph.refresh_irq_poll();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_powman_lines_reach_both_processors() {
        let mut s = Rp2350System::new();
        s.core1_running = true;
        sysctrl::write(&mut s.periph, 0x401000e8, 0x5afe000f, WriteKind::Normal, 0);
        s.settle_peripheral_irqs();
        assert_eq!(s.irq_lines, [3 << 44; 2]);
    }
    #[test]
    fn power_down_waits_for_both_wfi_and_retains_upper_ram() {
        let mut s = Rp2350System::new();
        s.core1_running = true;
        s.wfi_sleeping[0] = true;
        s.wfe_sleeping[1] = true;
        s.bus.sram_mut().as_mut_slice().fill(42);
        sysctrl::write(&mut s.periph, 0x40100038, 0x5afe00e0, WriteKind::Normal, 0);
        s.settle_peripheral_irqs();
        assert_eq!(s.periph.sysctrl.rom.powman.read(0x38), 0x10e0);
        s.wfi_sleeping[1] = true;
        s.settle_peripheral_irqs();
        assert!(s.is_dormant());
        assert_eq!(s.bus.sram().read8(0x20000000), None);
        assert_eq!(s.bus.sram().read8(0x20040000), Some(42));
    }
    #[test]
    fn unavailable_timer_halts_before_switching_ram() {
        let mut s = Rp2350System::new();
        let p = &mut s.periph.sysctrl.rom.powman;
        p.write(0x34, 0x5afe0000, WriteKind::Normal);
        p.write(0x88, 0x5afe0102, WriteKind::Normal);
        p.write(0x38, 0x5afe00f0, WriteKind::Normal);
        s.wfi_sleeping[0] = true;
        s.settle_power();
        assert!(s.halted);
        assert!(s.halt_reason.as_ref().unwrap().contains("LPOSC"));
        assert_eq!(
            s.fork().unwrap().bus.sram().size(),
            RP2350_MEMORY_MAP.sram_size
        );
    }
    #[test]
    fn boot_requires_retained_thumb_code() {
        for (req, valid) in [(0xc0, true), (0xe0, false)] {
            let mut s = Rp2350System::new();
            let pc = 0x20000101;
            let p = &mut s.periph.sysctrl.rom.powman;
            for (i, w) in [0xb007c0d3, pc ^ 0x4ff83f2d, 0x20080000, pc]
                .into_iter()
                .enumerate()
            {
                p.write(0xd0 + i as u32 * 4, w, WriteKind::Normal);
            }
            p.write(0x8c, 0x5afe01c1, WriteKind::Normal);
            p.write(0x38, 0x5afe0000 | req, WriteKind::Normal);
            s.wfi_sleeping[0] = true;
            s.settle_power();
            s.set_external_gpio_input(2);
            s.wait_power(Tick(1));
            assert_eq!(!s.halted, valid);
            if valid {
                let CpuCore::Arm(c) = &s.core0 else { panic!() };
                assert_eq!(c.pc(), pc - 1);
            }
        }
    }
    #[test]
    fn live_sram_banks_follow_power_and_restore() {
        let mut s = Rp2350System::new();
        s.bus.sram_mut().as_mut_slice().fill(42);
        for state in [2, 0, 1, 0] {
            sysctrl::write(
                &mut s.periph,
                0x40100038,
                0x5afe0000 | (state << 4),
                WriteKind::Normal,
                0,
            );
            s.settle_power();
            s = s.fork().unwrap();
            assert_eq!(s.bus.sram().read8(0x20000000), (state != 2).then_some(0));
            assert_eq!(s.bus.sram().contains(0x20081fff), state != 1);
        }
        assert_eq!(s.bus.sram().read8(0x20081fff), Some(0));
    }
}
