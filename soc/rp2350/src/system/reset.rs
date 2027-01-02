//! RP2350 watchdog system and subsystem reset (datasheet §§5.2.4, 7.4, 12.9).

use super::*;

impl Rp2350System {
    pub fn run_pin_reset(&mut self) {
        self.chip_reset(18);
    }

    pub fn inject_brownout(&mut self) {
        if self.periph.sysctrl.rom.powman.read(0x1c) & 1 != 0 {
            self.chip_reset(17);
        }
    }

    /// Hosts can use the effective setting to decide which detectors fire.
    pub fn glitch_sensitivity(&self, detector: u8) -> Result<u8, &'static str> {
        let r = &self.periph.sysctrl.rom;
        r.glitch.sensitivity(detector, r.otp.critical_flags())
    }

    pub fn inject_glitch(&mut self, detector: u8) -> Result<(), &'static str> {
        if detector >= 4 {
            return Err("glitch detector index must be 0..=3");
        }
        let g = &mut self.periph.sysctrl.rom.glitch;
        g.write(0x14, 1 << detector, WriteKind::Normal);
        if g.armed(self.periph.sysctrl.rom.otp.critical_flags()) {
            self.chip_reset(26);
        }
        Ok(())
    }

    pub(super) fn chip_reset(&mut self, bit: u8) {
        let s = &mut self.periph.sysctrl;
        if bit <= 21 {
            let time = s.sys_clock.time(self.current_tick.0);
            s.rom.powman.reset_manager(bit, time);
        } else {
            s.rom.powman.record_reset(bit);
        }
        s.rom.otp.reset_chip();
        let glitch = s.rom.glitch.clone();
        s.psm = Default::default();
        s.watchdog = Default::default();
        if let Some(store) = &mut self.lenient_mmio {
            store.clear_values();
        }
        self.switch_ram();
        self.apply_reset_domains(0x01ff_ffff, 0);
        if bit == 26 {
            // §10.9.2 keeps POWMAN running during the nominal 120 µs reset.
            let ready = self.time().0 + crate::timer::SYS_CLK_HZ * 120 / 1_000_000;
            let s = &mut self.periph.sysctrl;
            s.xosc.power = mimop_rp_common::Dormant::Starting(s.sys_clock.tick(ready));
        }
        if bit >= 26 {
            self.periph.sysctrl.rom.glitch = glitch;
        }
    }

    pub fn inject_watchdog_reset(&mut self) {
        self.periph.sysctrl.watchdog.fire_timer(self.current_tick.0);
        self.reset_watchdog_domains();
    }
    #[cold]
    #[inline(never)]
    pub(super) fn watchdog_reset(&mut self) {
        self.periph.sysctrl.watchdog.fire(self.current_tick.0);
        self.reset_watchdog_domains();
    }

    #[cold]
    #[inline(never)]
    fn reset_watchdog_domains(&mut self) {
        let mut domains = self.periph.sysctrl.psm.watchdog_reset_domains();
        // §6.4 WDSEL only escalates watchdog resets reaching CLOCKS or earlier.
        let wdsel = self.periph.sysctrl.rom.powman.read(0x30);
        if domains & (1 << 5) != 0 && wdsel & 0x1111 != 0 {
            domains = 0x01ff_ffff;
            let time = self.time().0;
            let p = &mut self.periph.sysctrl.rom.powman;
            if wdsel & 0x11 != 0 {
                p.reset_manager(if wdsel & 1 != 0 { 22 } else { 23 }, time);
            } else {
                p.record_reset(if wdsel & 256 != 0 { 24 } else { 28 });
            }
            // §7.3.1: chip-level resets include the PSM and watchdog scratch.
            self.periph.sysctrl.psm = Default::default();
            self.periph.sysctrl.watchdog = Default::default();
        }
        let peripherals = self.periph.sysctrl.resets.read(4);
        if domains & (1 << 4) == 0 {
            self.periph.sysctrl.resets.assert_watchdog_selected();
        }
        if let Some(store) = &mut self.lenient_mmio {
            store.clear_values();
        }
        self.apply_reset_domains(domains, peripherals);
    }

    /// §3.9. `ARCHSEL` decides which processor leaves its warm reset.
    pub(super) fn connect_core(&mut self, core: usize) {
        let otp = &mut self.periph.sysctrl.rom.otp;
        otp.sample_architecture(core);
        let riscv = otp.selects_riscv(core);
        let slot = if core == 0 {
            &mut self.core0
        } else {
            &mut self.core1
        };
        if riscv != matches!(slot, CpuCore::RiscV(_)) {
            *slot = if riscv {
                riscv::core(core as u32, &self.errata)
            } else {
                CpuCore::Arm(CpuState::default())
            };
        }
    }

    /// §3.9.1. The boot ROM restarts both cores in the architecture of the image that it found.
    /// Returns whether it did.
    fn switch_to_image_architecture(&mut self) -> bool {
        let sysctrl = &mut self.periph.sysctrl;
        let (w, otp) = (&sysctrl.watchdog, &mut sysctrl.rom.otp);
        let vector = w.scratch(4) == 0xb007_c0d3
            && w.scratch(5) == w.scratch(7) ^ 0x4ff8_3f2d
            && w.scratch(7) != 0xb007_c0d3;
        let Some(target) = self.boot_target.filter(|_| !vector) else {
            return false;
        };
        // The boot ROM compares the image with the core it runs on, so a matching core 0
        // keeps the selection of core 1.
        let riscv = target.arch == Arch::RiscV;
        if otp.selects_riscv(0) == riscv {
            return false;
        }
        otp.select_architecture(if riscv { 3 } else { 0 });
        otp.selects_riscv(0) == riscv
    }

    #[cold]
    #[inline(never)]
    pub(super) fn apply_reset_domains(&mut self, domains: u32, peripherals: u32) {
        let peripherals = if domains & (1 << 4) != 0 {
            sysctrl::RESETS_MASK
        } else {
            peripherals
        };
        self.profile.end_lazy_pwm_resolves(self.current_tick.0);
        if peripherals & (1 << 16) != 0 {
            self.periph.pwm.end_lazy(self.current_tick.0);
        } else {
            self.periph.pwm.sync_lazy(self.current_tick.0);
        }
        if peripherals & ((1 << 16) | (1 << 6)) != 0 {
            self.periph.quiet_pwm = (0, 0);
        }
        let now = self.current_tick;
        let p = &mut self.periph;
        if peripherals & 1 != 0 {
            p.adc.reset_keep_host_inputs();
        }
        if peripherals & (1 << 16) != 0 {
            p.pwm = Pwm::with_layout(PwmLayout::RP2350);
            self.gpio_dirty = true;
        }
        if domains & (1 << 20) != 0
            && let Some(qmi) = &mut p.qmi
        {
            qmi.reset_controller(&mut self.bus);
        }
        let s = &mut p.sysctrl;
        // §§7.4.1, 7.5.3: the PSM stages and RESETS select hardware
        // independently of the reset vector. OTP rows survive (§13).
        if domains & 1 != 0 {
            s.rom.glitch = Default::default();
        }
        if domains & (1 << 22) != 0 {
            s.rom.accessctrl = Default::default();
        }
        if domains & (1 << 2) != 0 {
            let time = s.sys_clock.time(now.0);
            s.rom.rosc.reset(time);
        }
        if domains & (1 << 1) != 0 {
            s.rom.otp.reset_control(domains & 1 != 0);
        } else if domains & 1 != 0 {
            s.rom.otp.reset_processor_controls();
        }
        s.rom.reset_peripherals(peripherals);
        // FRCE_ON cannot stop the PSM sequence on production silicon (§7.4.2).
        let proc0 = domains & ((1 << 0) | (1 << 23)) != 0;
        let mut proc1 = domains & ((1 << 0) | (1 << 24)) != 0;
        if domains & (1 << 3) != 0 {
            s.xosc = Default::default();
        }
        if domains & (1 << 5) != 0 {
            s.clocks = sysctrl::Clocks::for_variant(self.variant);
            s.sys_clock.reset();
            s.ticks.reset(now.0);
        }
        if domains & (1 << 4) != 0 {
            s.resets = Default::default();
        }
        if domains & (1 << 9) != 0 {
            // BOOTRAM is distinct from SRAM: its 1 KB remains, but ROM
            // scratch locks and WRITE_ONCE latches re-arm on domain reset.
            s.bootram.reset_registers_keep_ram();
        }
        if domains & (1 << 21) != 0 {
            let host_active = p.sio.host_input_active();
            let host_levels =
                u64::from(p.sio.gpio.input()) | (u64::from(p.sio.gpio_hi.input()) << 32);
            p.sio = Sio::with_errata(self.errata);
            p.sio.interrupts.reset_at(now.0);
            if host_active {
                p.sio.set_host_input(host_levels);
            } else {
                // Resetting SIO leaves the pad controls and pulls intact.
                p.sio.gpio.set_input(host_levels as u32);
                p.sio.gpio_hi.set_input((host_levels >> 32) as u32);
            }
        }
        if peripherals & (1 << 2) != 0 {
            s.clocks.leave_apb(2);
            s.clocks.apb.dma = None;
            self.dma = DmaControllerN::new().with_errata(
                self.errata.has(crate::errata::RP2350_E5),
                self.errata.has(crate::errata::RP2350_E8),
            );
        }
        if peripherals & (1 << 6) != 0 {
            let pads = p.io_bank0.pads.clone();
            p.io_bank0 = IoBank0::new(IO_BANK0_BASE, GPIO_COUNT);
            p.io_bank0.pads = pads;
        }
        if peripherals & (1 << 9) != 0 {
            // §9.7: reasserting isolation retains the previous drive.
            let out = banks(self.resolved_gpio.out(), self.resolved_gpio_hi.out());
            let oe = banks(self.resolved_gpio.oe(), self.resolved_gpio_hi.oe());
            let previous = (out & oe) | (banks(p.sio.gpio.input(), p.sio.gpio_hi.input()) & !oe);
            for pin in 0..48 {
                p.io_bank0.pads.configure(pin, 0x116, out, oe, previous);
            }
            s.pads.reset_selected(true, false);
        }
        if peripherals & (1 << 11) != 0 {
            p.pio0 = PioBlock::new();
        }
        if peripherals & (1 << 12) != 0 {
            p.pio1 = PioBlock::new();
        }
        if peripherals & (1 << 13) != 0 {
            p.pio2 = PioBlock::new();
        }
        if peripherals & (1 << 14) != 0 {
            s.pll_sys = Default::default();
        }
        if peripherals & (1 << 15) != 0 {
            s.pll_usb = Default::default();
        }
        if peripherals & (1 << 4) != 0 {
            p.i2c0 = I2c::new();
            p.i2c_bus.reset_controller(0, now.0);
        }
        if peripherals & (1 << 5) != 0 {
            p.i2c1 = I2c::new();
            p.i2c_bus.reset_controller(1, now.0);
        }
        if peripherals & (1 << 18) != 0 {
            p.spi0 = Spi::new();
        }
        if peripherals & (1 << 19) != 0 {
            p.spi1 = Spi::new();
        }
        if peripherals & 2 != 0 {
            s.busctrl = Default::default();
        }
        if peripherals & (1 << 20) != 0 {
            s.syscfg = Default::default();
        }
        s.refresh_bus();
        if peripherals & (1 << 21) != 0 {
            s.sysinfo = sysctrl::Sysinfo::new(self.variant);
        }
        if peripherals & (1 << 3) != 0 {
            p.hstx = Hstx::new();
        }
        if peripherals & (1 << 23) != 0 {
            p.timer0.reset_at(now);
        }
        if peripherals & (1 << 24) != 0 {
            p.timer1.reset_at(now);
        }
        if peripherals & (1 << 26) != 0 {
            p.uart0.reset_keep_host_state();
        }
        if peripherals & (1 << 27) != 0 {
            p.uart1.reset_keep_host_state();
        }
        if peripherals & (1 << 28) != 0 {
            s.usb.reset();
        }
        if domains & ((1 << 3) | (1 << 5)) != 0
            || peripherals & ((1 << 14) | (1 << 15) | (1 << 26) | (1 << 27)) != 0
        {
            s.update_uart_clock(&mut p.uart0, &mut p.uart1, now.0);
        }
        p.refresh_sys_clock(now.0);
        // RP2350 §9.4. SPI samples pads using the post-reset PIO mapping.
        if domains & (1 << 22) != 0 || peripherals & (0b111 << 11) != 0 {
            p.refresh_isolation();
        }
        p.sync_spi(now.0);
        p.reset_qspi(peripherals);
        p.settle_qspi();
        p.schedule_usb(now.0);
        let rom = matches!(self.boot_mode, bootrom::BootMode::RomFlash(_));
        if proc0 && !rom {
            proc1 |= self.switch_to_image_architecture();
        }
        for (core, reset) in [proc0, proc1].into_iter().enumerate() {
            if reset {
                self.connect_core(core);
            }
        }
        let p = &mut self.periph;
        if proc0 && let CpuCore::Arm(core) = &mut self.core0 {
            *core = CpuState::default();
            if matches!(self.boot_mode, bootrom::BootMode::RomFlash(_)) {
                core.coproc.enable_security();
            }
            self.nvic0 = Nvic::new();
            self.mpu0 = Mpu::new();
            self.scs0 = Scs::new();
            if matches!(self.boot_mode, bootrom::BootMode::RomFlash(_)) {
                self.scs0.sau = Some(crate::security::Sau::default());
            }
            self.wfe_sleeping[0] = false;
            self.wfi_sleeping[0] = false;
            self.halted = false;
            self.halt_reason = None;
            self.lockup = None;
            if let bootrom::BootMode::RomFlash(rom) = &self.boot_mode {
                core.reg.set_pc(rom.reset_pc());
                core.reg.set_sp_main(rom.initial_sp_word() & !3);
            } else {
                let watchdog = &mut p.sysctrl.watchdog;
                let magic = watchdog.scratch(4) == 0xb007_c0d3;
                if magic {
                    watchdog.set_scratch(4, 0);
                }
                let valid = magic && watchdog.scratch(5) == watchdog.scratch(7) ^ 0x4ff8_3f2d;
                if valid && watchdog.scratch(7) != 0xb007_c0d3 {
                    if watchdog.scratch(7) & 1 == 0 {
                        // The ROM hangs this Arm core on a RISC-V-style PC.
                        self.halted = true;
                        self.halt_reason = Some("watchdog boot vector lacks Thumb bit".into());
                    } else {
                        // The ROM resumes flash boot if this vector returns;
                        // this HLE entry does not model that return path.
                        core.reg.set_sp_main(watchdog.scratch(6));
                        core.reg.set_pc(watchdog.scratch(7) & !1);
                    }
                } else {
                    if valid {
                        match watchdog.scratch(6) {
                            4 => {} // FLASH_UPDATE continues through flash boot.
                            2 => {
                                self.halted = true;
                                self.halt_reason =
                                    Some("watchdog BOOTSEL boot is not modelled".into());
                            }
                            3 => {
                                self.halted = true;
                                self.halt_reason =
                                    Some("watchdog RAM_IMAGE boot is not modelled".into());
                            }
                            _ => {
                                self.halted = true;
                                self.halt_reason = Some("unknown watchdog boot type".into());
                            }
                        }
                    }
                    if let Some(target) = self.boot_target.filter(|t| t.arch == Arch::Arm) {
                        core.reg.set_pc(target.pc);
                        core.reg.set_sp_main(target.sp);
                        core.reg.msplim = target.msplim.unwrap_or(0);
                        self.scs0.write(0xD08, target.vtor);
                    } else if !self.halted {
                        self.halted = true;
                        let reason = match self.boot_target {
                            Some(_) => "the image is for the RISC-V cores, and the chip starts Arm",
                            None => "watchdog flash boot without a loaded IMAGE_DEF target",
                        };
                        self.halt_reason = Some(reason.into());
                    }
                }
            }
        }
        if proc1 && let CpuCore::Arm(core) = &mut self.core1 {
            *core = CpuState::default();
            if matches!(self.boot_mode, bootrom::BootMode::RomFlash(_)) {
                core.coproc.enable_security();
            }
            self.nvic1 = Nvic::new();
            self.mpu1 = Mpu::new();
            self.scs1 = Scs::new();
            if matches!(self.boot_mode, bootrom::BootMode::RomFlash(_)) {
                self.scs1.sau = Some(crate::security::Sau::default());
            }
            self.core1_running = matches!(self.boot_mode, bootrom::BootMode::RomFlash(_));
            if let bootrom::BootMode::RomFlash(rom) = &self.boot_mode {
                core.reg.set_pc(rom.reset_pc());
                core.reg.set_sp_main(rom.initial_sp_word() & !3);
            } else {
                self.boot_protocol = Core1BootProtocol::new();
            }
            self.wfe_sleeping[1] = false;
            self.wfi_sleeping[1] = false;
        }
        if proc0 || proc1 {
            // §3.6.3 holds the RCP fault NMI until warm reset. A
            // watchdog reset of PROC0 is warm; PROC1-only is a subsystem
            // reset, like launch_core1(), and keeps the shared latch.
            if proc0 {
                self.rcp.fault = None;
                self.rcp.cores[0] = Default::default();
                self.rcp.until[0] = 0;
                self.periph.sysctrl.clocks.set_restart(0, 0);
                self.periph.sysctrl.clocks.leave_apb(0);
                self.global_monitor.clear_core(0);
            }
            if proc1 {
                self.rcp.cores[1] = self.arch_sel().secondary_rcp();
                self.rcp.until[1] = 0;
                self.periph.sysctrl.clocks.set_restart(1, 0);
                self.periph.sysctrl.clocks.leave_apb(1);
                self.global_monitor.clear_core(1);
            }
            self.decode_cache = DecodeCache::new();
            self.clear_block_cache();
        }
        if proc1 && matches!(self.core1, CpuCore::RiscV(_)) {
            self.core1 = riscv::core(1, &self.errata);
            self.core1_running = rom;
            self.boot_protocol = Core1BootProtocol::new();
            self.wfi_sleeping[1] = false;
            self.wfe_sleeping[1] = false;
            self.nvic1 = Nvic::new();
        }
        if proc0 && matches!(self.core0, CpuCore::RiscV(_)) {
            self.core0 = riscv::core(0, &self.errata);
            self.wfi_sleeping[0] = false;
            self.wfe_sleeping[0] = false;
            self.nvic0 = Nvic::new();
            self.halted = false;
            self.halt_reason = None;
        }
        if proc0 && !rom && matches!(self.core0, CpuCore::RiscV(_)) {
            let w = &mut self.periph.sysctrl.watchdog;
            let magic = w.scratch(4) == 0xb007_c0d3;
            if magic {
                w.set_scratch(4, 0);
            }
            let vector = magic && w.scratch(5) == w.scratch(7) ^ 0x4ff8_3f2d;
            let entry = if vector && w.scratch(7) != 0xb007_c0d3 {
                Some((w.scratch(7), w.scratch(6)))
            } else if vector && w.scratch(6) != 4 {
                None
            } else {
                self.boot_target
                    .filter(|t| t.arch == Arch::RiscV)
                    .map(|t| (t.pc, t.sp))
            };
            let CpuCore::RiscV(h) = &mut self.core0 else {
                unreachable!()
            };
            if let Some((pc, sp)) = entry.filter(|(pc, _)| pc & 1 == 0) {
                h.set_pc(pc);
                h.set_reg(2, sp);
            } else {
                let pc = h.pc();
                self.halt_riscv(0, pc, "unsupported watchdog boot target");
            }
        }
        if proc0 && self.periph.sysctrl.rom.otp.invalid_architecture() {
            self.halted = true;
            self.halt_reason =
                Some("the OTP flags select no architecture, so the chip does not boot".into());
        }
        // D.2.6 checks the retained PSM state on every core 0 boot path.
        if proc0 && self.e19_watchdog_hang && self.periph.sysctrl.psm.read(4) & !(1 << 24) != 0 {
            self.halted = true;
            self.halt_reason = Some("RP2350-E19 boot ROM hang".into());
        }
        self.sync_systick();
        // SRAM0-9 and external flash storage survive subsystem reset.
        self.irq_lines = [0; 2];
        // Preserve the MMIO batch break so a ROM reset ends its window.
        self.poll_ff_armed = false;
        self.poll_ff_backoff = PollFfBackoff::default();
        self.poll_lap_cache = None;
        self.gpio_dirty = true;
        self.resolve_dirty_gpio();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::errata::{ErrataConfig, Override};

    #[test]
    fn pwm_and_io_bank_resets_materialize_lazy_window() {
        for peripheral in [1 << 16, 1 << 6] {
            let mut sys = Rp2350System::new();
            enable_pads(&mut sys, &[0]);
            sys.periph.io_bank0.write(IO_BANK0_BASE + 4, 4);
            let pwm = sys.periph.pwm_mut();
            pwm.write(0x0c, 3);
            pwm.write(0x10, 7);
            pwm.write(0, 1);
            sys.resolve_gpio();
            assert_ne!(sys.resolved_gpio.oe() & 1, 0);
            sys.periph.quiet_pwm = quiet_pwm_masks(&sys.periph);
            sys.periph.pwm.begin_lazy(0);
            sys.profile.begin_lazy_pwm_resolves(0);
            sys.current_tick = Tick(10);
            sys.apply_reset_domains(0, peripheral);
            assert_eq!(sys.periph.quiet_pwm, (0, 0));
            assert_eq!(sys.resolved_gpio.oe() & 1, 0);
            #[cfg(feature = "profile")]
            assert_eq!(sys.profile.gpio_resolves, 12);
            if peripheral == 1 << 16 {
                assert!(!sys.periph.pwm.is_lazy());
                assert!(!sys.periph.pwm.has_any_enabled());
            } else {
                assert!(sys.periph.pwm.is_lazy());
                sys.periph.pwm.end_lazy(10);
                assert!(sys.periph.pwm.has_any_enabled());
            }
        }
    }

    #[test]
    fn xip_domain_resets_qmi_controller_but_keeps_external_flash() {
        let mut sys = Rp2350System::new();
        let mut qmi = crate::qmi::Qmi::with_capacity(sys.bus.xip().size());
        qmi.write(0x14, 0x6b, sys.bus.xip_mut().as_mut_slice());
        qmi.flash.jedec_id[0] = 0x99;
        sys.periph.qmi = Some(qmi);
        sys.bus.xip_mut().load(0x1000_0100, &[0x42]);
        sys.apply_reset_domains(1 << 20, 0);
        let qmi = sys.periph.qmi.as_mut().unwrap();
        assert_eq!(qmi.read(0x14), crate::qmi::Qmi::default().read(0x14));
        assert_eq!(qmi.flash.jedec_id[0], 0x99);
        assert_eq!(sys.bus.xip().read8(0x1000_0100), Some(0x42));
    }

    #[test]
    fn injected_watchdog_timer_keeps_e19_boot_hang() {
        let variant = crate::errata::REGISTRY.variant("A2", "QFN80").unwrap();
        let mut sys = Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap();
        sys.boot_target = Some(image_def::BootTarget {
            pc: 0x2000_0100,
            sp: 0x2008_0000,
            vtor: 0,
            msplim: None,
            arch: Arch::Arm,
        });
        sys.periph.sysctrl.psm.write(4, 1 << 21, WriteKind::Normal);
        sys.periph.sysctrl.psm.write(8, 1 << 23, WriteKind::Normal);
        sys.inject_watchdog_reset();
        assert_eq!(sys.periph.sysctrl.watchdog.read(8, sys.current_tick.0), 1);
        assert_eq!(sys.halt_reason(), Some("RP2350-E19 boot ROM hang"));
    }

    // RP2350 D.2.6. SYSRESETREQ re-enters the boot path without a watchdog event.
    #[test]
    fn e19_core_reset_in_rom() {
        for (rev, byte, off, hang) in [
            ("A2", 2, false, true),
            ("A2", 2, true, false),
            ("A3", 3, false, false),
        ] {
            let mut c = ErrataConfig::new(crate::errata::REGISTRY.variant(rev, "QFN60").unwrap());
            if off {
                c = c.with_override("RP2350-E19", Override::ForceOff);
            }
            let mut s = Rp2350System::with_errata(c).unwrap();
            let mut image = bootrom::ROM_IMAGE;
            image[0x13] = byte;
            image[4..8].copy_from_slice(&0x101u32.to_le_bytes());
            image[0x10..0x13].copy_from_slice(b"Mu\x02");
            let rom = bootrom::BootRom::new(image).unwrap();
            s.set_boot_mode(bootrom::BootMode::RomFlash(rom)).unwrap();
            s.periph.sysctrl.psm.write(4, 1 << 21, WriteKind::Normal);
            s.apply_reset_domains(1 << 23, 0);
            assert_eq!(s.halt_reason() == Some("RP2350-E19 boot ROM hang"), hang);
        }
    }

    #[test]
    fn e19_watchdog_boot_hang_and_workarounds() {
        for (step, override_off, frce_off, domains, hangs) in [
            ("A2", false, 1 << 21, 1 << 23, true),
            ("A2", false, 1 << 21, 1, true),
            ("A2", false, 1 << 24, 1 << 23, false),
            ("A2", false, 0, 1 << 23, false),
            ("A2", false, 1 << 21, 1 << 24, false),
            ("A2", true, 1 << 21, 1 << 23, false),
            ("A4", false, 1 << 21, 1 << 23, false),
        ] {
            for batched in [false, true] {
                let variant = crate::errata::REGISTRY.variant(step, "QFN80").unwrap();
                let mut config = ErrataConfig::new(variant);
                if override_off {
                    config = config.with_override("RP2350-E19", Override::ForceOff);
                }
                let mut sys = Rp2350System::with_errata(config).unwrap();
                sys.boot_target = Some(image_def::BootTarget {
                    pc: 0x2000_0100,
                    sp: 0x2008_0000,
                    vtor: 0,
                    msplim: None,
                    arch: Arch::Arm,
                });
                sys.periph.sysctrl.psm.write(4, frce_off, WriteKind::Normal);
                sys.periph.sysctrl.psm.write(8, domains, WriteKind::Normal);
                sys.periph
                    .sysctrl
                    .watchdog
                    .write(0, 1 << 31, WriteKind::Set, 0);
                if batched {
                    sys.run_until(Tick(1));
                } else {
                    sys.step_one();
                }
                assert_eq!(sys.periph.sysctrl.psm.read(4), frce_off);
                assert_eq!(
                    sys.is_halted(),
                    hangs,
                    "{step:?} {frce_off:#x} {domains:#x}"
                );
                if hangs {
                    assert_eq!(sys.halt_reason(), Some("RP2350-E19 boot ROM hang"));
                }
            }
        }
    }

    fn arm(sys: &Rp2350System, core: usize) -> &CpuState {
        match if core == 0 { &sys.core0 } else { &sys.core1 } {
            CpuCore::Arm(state) => state,
            CpuCore::RiscV(_) => panic!("test requires Arm"),
        }
    }

    #[test]
    fn clocks_selection_restarts_later_stages_and_both_cores() {
        let mut sys = Rp2350System::new();
        sys.boot_target = Some(image_def::BootTarget {
            pc: 0x2000_0100,
            sp: 0x2008_0000,
            vtor: 0x2000_0000,
            msplim: Some(0x2007_0000),
            arch: Arch::Arm,
        });
        sys.launch_core1(0x2000_0201, 0x2008_1000, 0x2000_0000);
        sys.periph.sio.gpio.set_out(7);
        let CpuCore::Arm(c0) = &mut sys.core0 else {
            unreachable!()
        };
        c0.reg.set_pc(0x2000_0300);
        sys.periph.sysctrl.psm.write(8, 1 << 5, WriteKind::Normal);
        sys.periph
            .sysctrl
            .watchdog
            .write(0, 1 << 31, WriteKind::Set, 0);
        sys.watchdog_reset();
        assert_eq!(arm(&sys, 0).reg.pc(), 0x2000_0100);
        assert_eq!(arm(&sys, 0).reg.msplim, 0x2007_0000);
        assert_eq!(sys.scs0.read(0xD08), 0x2000_0000);
        assert!(!sys.core1_is_running());
        assert_eq!(arm(&sys, 1).reg.pc(), 0);
        assert_eq!(sys.periph.sysctrl.clocks.read(0x30, 0), 0);
        assert_eq!(sys.periph.sio.gpio.out(), 0);
    }

    #[test]
    fn proc1_selection_only_stops_core1() {
        let mut sys = Rp2350System::new();
        sys.launch_core1(0x2000_0201, 0x2008_1000, 0x2000_0000);
        let CpuCore::Arm(core) = &mut sys.core0 else {
            unreachable!()
        };
        core.reg.set_pc(0x2000_0300);
        sys.periph.sio.gpio.set_out(7);
        sys.periph.uart0.write(0x30, 0x301);
        sys.periph.sysctrl.psm.write(8, 1 << 24, WriteKind::Normal);
        sys.periph
            .sysctrl
            .watchdog
            .write(0, 1 << 31, WriteKind::Set, 0);
        sys.watchdog_reset();
        assert_eq!(arm(&sys, 0).reg.pc(), 0x2000_0300);
        assert!(!sys.core1_is_running());
        assert_eq!(sys.periph.sio.gpio.out(), 7);
        assert_eq!(sys.periph.uart0.read(0x30), 0x301);
    }

    #[test]
    fn watchdog_peripheral_selection_asserts_reset_without_psm_resets() {
        let mut sys = Rp2350System::new();
        let resets = &mut sys.periph.sysctrl.resets;
        resets.write(0, 0, WriteKind::Normal);
        resets.write(4, 1 << 26, WriteKind::Normal);
        sys.periph.uart0.write(0x30, 0x301);
        sys.periph
            .sysctrl
            .watchdog
            .write(0, 1 << 31, WriteKind::Set, 0);
        sys.watchdog_reset();
        assert_ne!(sys.periph.sysctrl.resets.read(0) & (1 << 26), 0);
        assert_eq!(sys.periph.sysctrl.resets.read(8) & (1 << 26), 0);
        assert_eq!(sys.periph.uart0.read(0x30), 0);
    }

    #[test]
    fn flash_boot_without_loaded_target_halts_explicitly() {
        let mut sys = Rp2350System::new();
        sys.periph.sysctrl.psm.write(8, 1 << 23, WriteKind::Normal);
        sys.periph
            .sysctrl
            .watchdog
            .write(0, 1 << 31, WriteKind::Set, 0);
        sys.watchdog_reset();
        assert_eq!(
            sys.halt_reason(),
            Some("watchdog flash boot without a loaded IMAGE_DEF target")
        );
    }

    #[test]
    fn scratch_vector_and_special_types() {
        let mut sys = Rp2350System::new();
        sys.boot_target = Some(image_def::BootTarget {
            pc: 0x1000_0100,
            sp: 0x2008_0000,
            vtor: 0x1000_0000,
            msplim: Some(0x2007_0000),
            arch: Arch::Arm,
        });
        let w = &mut sys.periph.sysctrl.watchdog;
        w.set_scratch(4, 0xb007_c0d3);
        w.set_scratch(7, 0x2000_0101);
        w.set_scratch(5, 0x2000_0101 ^ 0x4ff8_3f2d);
        w.set_scratch(6, 0x2008_1000);
        sys.apply_reset_domains(1 << 23, 0);
        assert_eq!(arm(&sys, 0).reg.pc(), 0x2000_0100);
        assert_eq!(arm(&sys, 0).reg.sp_main(), 0x2008_1000);
        assert_eq!(sys.periph.sysctrl.watchdog.scratch(4), 0);
        sys.periph.sysctrl.watchdog.set_scratch(4, 0xb007_c0d3);
        sys.periph.sysctrl.watchdog.set_scratch(5, 0);
        sys.apply_reset_domains(1 << 23, 0);
        assert_eq!(arm(&sys, 0).reg.pc(), 0x1000_0100);
        assert_eq!(arm(&sys, 0).reg.msplim, 0x2007_0000);
        assert_eq!(sys.scs0.read(0xD08), 0x1000_0000);
        for (pc, sp, expected) in [
            (
                0x2000_0100,
                0x2008_1000,
                Some("watchdog boot vector lacks Thumb bit"),
            ),
            (
                0xb007_c0d3,
                2,
                Some("watchdog BOOTSEL boot is not modelled"),
            ),
            (
                0xb007_c0d3,
                3,
                Some("watchdog RAM_IMAGE boot is not modelled"),
            ),
            (0xb007_c0d3, 4, None),
        ] {
            let w = &mut sys.periph.sysctrl.watchdog;
            w.set_scratch(4, 0xb007_c0d3);
            w.set_scratch(7, pc);
            w.set_scratch(5, pc ^ 0x4ff8_3f2d);
            w.set_scratch(6, sp);
            sys.apply_reset_domains(1 << 23, 0);
            assert_eq!(sys.halt_reason(), expected);
            assert_eq!(w_scratch4(&sys), 0);
        }
    }

    fn w_scratch4(sys: &Rp2350System) -> u32 {
        sys.periph.sysctrl.watchdog.scratch(4)
    }

    #[test]
    fn timer_reset_uses_current_global_cell() {
        let mut sys = Rp2350System::new();
        sys.current_tick = Tick(150_000);
        assert_eq!(sys.periph.timer0.debug_read(sys.current_tick, 0x28), 1000);
        sys.apply_reset_domains(0, 1 << 23);
        assert_eq!(sys.current_tick, Tick(150_000));
        assert_eq!(sys.periph.timer0.debug_read(sys.current_tick, 0x28), 0);
    }

    #[test]
    fn uart_host_state_survives_selected_reset() {
        let mut sys = Rp2350System::new();
        let uart = &mut sys.periph.uart0;
        uart.set_rx_baud_override(Some(9_600));
        uart.write(0x24, 26);
        uart.write(0x2c, 0);
        uart.write(0x30, 0x301);
        uart.write(0, b'A' as u32);
        uart.commit_due_tx(0);
        uart.commit_due_tx(1_000_000);
        uart.inject_rx(b'B');
        let _ = uart.enqueue_rx_paced(b'C', 1_000_000);
        assert!(uart.rx_available());
        assert!(uart.has_pending_rx());
        sys.current_tick = Tick(1_000_000);
        sys.apply_reset_domains(0, 1 << 26);
        let uart = &mut sys.periph.uart0;
        assert_eq!(uart.rx_baud_override(), Some(9_600));
        assert_eq!(uart.drain_tx(), b"A");
        assert!(!uart.rx_available());
        assert!(!uart.has_pending_rx());
        assert_eq!(uart.read(0x30), 0);
    }

    #[test]
    fn clocks_reset_refreshes_uart_reference_and_keeps_ticks() {
        let mut sys = Rp2350System::new();
        sys.periph
            .sysctrl
            .ticks
            .write(0x34, 12, WriteKind::Normal, 0);
        sys.periph
            .sysctrl
            .ticks
            .write(0x30, 1, WriteKind::Normal, 0);
        sys.periph
            .sysctrl
            .clocks
            .write(0x30, 2, WriteKind::Normal, 0);
        sys.periph.uart0.set_ref_clk_hz(12_000_000);
        sys.periph.uart0.write(0x24, 26);
        sys.periph.uart0.write(0x2c, 0);
        sys.periph.uart0.write(0x30, 0x301);
        let before = sys.periph.uart0.rx_frame_ticks();
        sys.apply_reset_domains((1 << 3) | (1 << 5), 0);
        assert_eq!(sys.periph.sysctrl.ticks.read(0x30, 0), 0);
        assert_eq!(sys.periph.sysctrl.ticks.read(0x34, 0), 0);
        assert_eq!(sys.periph.sysctrl.clocks.read(0x30, 0), 0);
        assert_eq!(sys.periph.sysctrl.xosc.read(0, 0), 0);
        assert_ne!(sys.periph.uart0.rx_frame_ticks(), before);
    }

    #[test]
    fn pll_usb_reset_stops_the_clocks_that_it_feeds() {
        let mut sys = Rp2350System::new();
        let s = &mut sys.periph.sysctrl;
        s.xosc.write(12, 1, WriteKind::Normal, 0);
        s.xosc.write(0, 0x00fa_baa0, WriteKind::Normal, 0);
        let armed_at = 4000;
        assert!(s.xosc.stable(armed_at));
        s.pll_usb.write(8, 100, WriteKind::Normal, true);
        s.pll_usb.write(4, 0, WriteKind::Normal, true);
        s.pll_usb
            .write(12, (5 << 16) | (5 << 12), WriteKind::Normal, true);
        assert!(s.pll_usb.locked(true));
        s.clocks.write(0x30, 1, WriteKind::Normal, armed_at);
        assert_eq!(
            s.clocks.frequency_hz(
                sysctrl::Clock::Ref,
                &s.pll_sys,
                &s.pll_usb,
                &s.xosc,
                armed_at
            ),
            Some(48_000_000)
        );
        sys.periph.refresh_sys_clock(armed_at);
        sysctrl::write(
            &mut sys.periph,
            0x4010_8034,
            12,
            WriteKind::Normal,
            armed_at,
        );
        sysctrl::write(&mut sys.periph, 0x4010_8030, 1, WriteKind::Normal, armed_at);
        sysctrl::write(
            &mut sys.periph,
            0x400d_8004,
            10,
            WriteKind::Normal,
            armed_at,
        );
        sysctrl::write(
            &mut sys.periph,
            0x400d_8000,
            1 << 30,
            WriteKind::Set,
            armed_at,
        );
        assert_eq!(sys.periph.sysctrl.watchdog.watchdog_deadline(), 4375);

        sys.current_tick = Tick(4150);
        sys.apply_reset_domains(0, 1 << 15);
        assert!(sys.periph.sysctrl.ticks.running(4));
        assert_eq!(sys.periph.sysctrl.watchdog.watchdog_deadline(), u64::MAX);
        // Table 591: clk_sys comes from the ring oscillator.
        assert!(!sys.is_dormant());
    }

    #[test]
    fn bootram_and_usb_memories_survive_register_reset() {
        let mut sys = Rp2350System::new();
        sys.periph
            .sysctrl
            .bootram
            .write(0, 0xfeed, WriteKind::Normal);
        sys.periph
            .sysctrl
            .bootram
            .write(0x800, 0xbeef, WriteKind::Normal);
        assert_eq!(sys.periph.sysctrl.bootram.read_mut(0x80c), 1);
        sys.periph
            .sysctrl
            .usb
            .write_word(sysctrl::USB_DPRAM, 0xcafe);
        sys.periph
            .sysctrl
            .usb
            .write(sysctrl::USB_REGS + 0x40, 1, WriteKind::Normal)
            .unwrap();
        sys.apply_reset_domains(1 << 9, 1 << 28);
        assert_eq!(sys.periph.sysctrl.bootram.read(0), 0xfeed);
        assert_eq!(sys.periph.sysctrl.bootram.read(0x800), 0);
        assert_eq!(sys.periph.sysctrl.bootram.read_mut(0x80c), 1);
        assert_eq!(
            sys.periph.sysctrl.usb.word(sysctrl::USB_DPRAM).unwrap(),
            0xcafe
        );
        assert_eq!(sys.periph.sysctrl.usb.read(sysctrl::USB_REGS + 0x40, 0), 4);
    }

    #[test]
    fn core1_boot_fifo_protocol_restarts_after_watchdog_reset() {
        let mut sys = Rp2350System::new();
        let sequence = [0, 0, 1, 0x2000_2000, 0x2008_0000, 0x2000_3001];
        for pass in 0..2 {
            for word in sequence {
                sys.periph.sio.fifo.push_rx(1, word);
                sys.handle_fifo_event(0, 1);
                assert_eq!(sys.periph.sio.read(0, 0x058), word);
            }
            assert!(sys.core1_is_running());
            if pass == 0 {
                sys.apply_reset_domains((1 << 21) | (1 << 24), 0);
                assert!(!sys.core1_is_running());
                assert!(!sys.periph.sio.fifo.has_rx(0));
                assert!(!sys.periph.sio.fifo.has_rx(1));
            }
        }
    }

    // RP2350 §3.6.3.1 lets core 1 enter Arm ROM without a salt write.
    #[test]
    fn hazard3_primary_forces_arm_secondary_salt_valid() {
        let mut sys = Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::Arm,
        });
        assert!(sys.rcp.cores[1].salt_valid);
        sys.apply_reset_domains(1 << 24, 0);
        assert!(sys.rcp.cores[1].salt_valid);
        assert!(!sys.rcp.cores[0].salt_valid);
    }

    #[test]
    fn rcp_fault_latch_clears_only_on_warm_processor_reset() {
        let mut sys = Rp2350System::new();
        sys.rcp.fault = Some(crate::cpu::rcp::RcpFaultKind::Panic);
        sys.apply_reset_domains(1 << 24, 0);
        assert!(sys.rcp.fault.is_some());
        sys.apply_reset_domains(1 << 23, 0);
        assert_eq!(sys.rcp.fault, None);
    }
}

// RP2350 §§6.4 (CHIP_RESET), 10.9. A glitch restarts the PSM and preserves POWMAN.
#[test]
fn chip_reset_sources() {
    let mut s = Rp2350System::new();
    assert_eq!(s.periph.sysctrl.rom.powman.read(0x2c), 1 << 16);
    s.periph
        .sysctrl
        .rom
        .powman
        .write(0x2c, 0x5afe0001, WriteKind::Normal);
    s.run_pin_reset();
    assert_eq!(s.periph.sysctrl.rom.powman.read(0x2c), (1 << 18) | 1);
    s.inject_brownout();
    assert_eq!(s.periph.sysctrl.rom.powman.read(0x2c), 1 << 17);
    s.periph.sysctrl.rom.glitch.write(0, 0, WriteKind::Normal);
    s.periph.sysctrl.rom.glitch.write(12, 1, WriteKind::Normal);
    s.periph
        .sysctrl
        .rom
        .glitch
        .write(0, 0x5bad, WriteKind::Normal);
    s.inject_glitch(2).unwrap();
    assert_eq!(s.periph.sysctrl.rom.powman.read(0x2c), 1 << 26);
    assert_eq!(s.periph.sysctrl.rom.glitch.read(16), 4);
}

#[test]
fn glitch_sensitivity_and_psm_restart_interval() {
    // RP2350 §10.9.2 and Tables 1005–1009. Detector 2 overrides the OTP setting.
    let mut s = Rp2350System::new();
    s.boot_target = Some(image_def::BootTarget {
        pc: 0x2000_0100,
        sp: 0x2008_0000,
        vtor: 0,
        msplim: None,
        arch: Arch::Arm,
    });
    s.periph
        .sysctrl
        .rom
        .glitch
        .write(8, 0xde00_1020, WriteKind::Normal);
    assert_eq!(s.glitch_sensitivity(2), Ok(2));
    assert_eq!(s.glitch_sensitivity(0), Ok(0));
    s.periph.sysctrl.rom.glitch.write(0, 0, WriteKind::Normal);
    s.inject_glitch(2).unwrap();
    assert!(s.is_dormant());
    s.run_until(Tick(809));
    let mut b = s.fork().unwrap();
    while s.current_tick() < Tick(18000) {
        assert!(s.step_one());
    }
    b.run_until(Tick(18000));
    assert!(!b.is_dormant());
    assert_eq!(s.current_tick(), b.current_tick());
    assert_eq!(b.periph.sysctrl.rom.glitch.read(16), 4);
    assert_eq!(s.periph.timer0, b.periph.timer0);
}
