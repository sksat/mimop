use super::*;
impl Rp2350System {
    #[cold]
    pub(super) fn settle_power(&mut self) {
        let stopped = self.periph.sysctrl.xosc.power.waiting()
            || self.wfi_sleeping[0] && (!self.core1_running || self.wfi_sleeping[1]);
        let p = &mut self.periph.sysctrl.rom.powman;
        p.advance(self.current_tick.0);
        if let Some(off) = p.transition(stopped) {
            if off & 8 == 0 && off & 3 != 0 {
                self.halted = true;
                self.halt_reason = Some(format!(
                    "POWMAN STATE {off:#x}: live SRAM bank isolation unsupported"
                ));
                return;
            }
            let (lo, hi) = self.bus.sram_mut().as_mut_slice().split_at_mut(0x40000);
            if off & 2 != 0 {
                lo.fill(0);
            }
            if off & 1 != 0 {
                hi.fill(0);
            }
            if off & 12 != 0
                && let Some(qmi) = &mut self.periph.qmi
            {
                qmi.cache_maintenance();
            }
            if off & 8 != 0 {
                self.periph.sysctrl.xosc.power = mimop_rp_common::Dormant::Running;
                self.periph.sysctrl.watchdog = Default::default();
                self.periph.sysctrl.psm = Default::default();
                self.apply_reset_domains(0x007ffffe, sysctrl::RESETS_MASK);
            }
        }
        let irq = self.periph.sysctrl.rom.powman.read(0xec);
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
        assert_eq!(s.bus.sram().read8(0x20000000), Some(0));
        assert_eq!(s.bus.sram().read8(0x20040000), Some(42));
    }
}
