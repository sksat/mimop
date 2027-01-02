//! SoC reset domains. RunPin acts between ticks; WATCHDOG acts after the firing tick.
//!
//! clk_sys remains 125 MHz through CLOCKS reset. TIMER starts at zero in the
//! current global microsecond cell, so an off-grid reset can shift its first
//! increment by less than one microsecond.

use super::*;
use crate::watchdog::WatchdogCause;
use mimop_rp_common::{Dormant, Held, HoldChange, HoldPin};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetCause {
    RunPin,
    WatchdogTimer,
    WatchdogForce,
}

const ALL_DOMAINS: u32 = 0x1ffff;
const ALL_RESETS: u32 = 0x01ff_ffff;

impl Rp2040System {
    pub fn inject_watchdog_reset(&mut self) {
        self.periph.watchdog.fire_timer(self.current_tick.0);
        self.reset_with_cause(ResetCause::WatchdogTimer);
    }
    pub fn inject_brownout(&mut self) {
        if self.periph.vreg.read(4) & 1 != 0 {
            self.run_pin_reset();
            self.periph.vreg = Vreg::new();
        }
    }

    /// A pulse on RUN at the host's current step boundary.
    pub fn run_pin_reset(&mut self) {
        if !self.periph.xosc.power.held() {
            self.reset_with_cause(ResetCause::RunPin);
        }
    }

    /// Whether the pin is low.
    pub fn held(&self, pin: HoldPin) -> bool {
        self.periph.xosc.power.holds(pin)
    }

    /// Changes a board pin that stops the chip while it is low.
    pub fn hold(&mut self, pin: HoldPin, low: bool) {
        let old = self.periph.xosc.power;
        let (next, lost) = match old.hold(pin, low) {
            HoldChange::None => return,
            HoldChange::Reset(next) => (next, false),
            HoldChange::PowerLoss(next) => (next, true),
        };
        if lost {
            self.bus.sram_mut().as_mut_slice().fill(0);
            self.periph.usb.clear_ram();
            self.periph.qspi.flash.power_cycle();
            self.flush_code_caches();
            if self
                .boot_params
                .as_ref()
                .is_some_and(|p| (0x2000_0000..0x3000_0000).contains(&p.entry_point))
            {
                self.boot_params = None;
            }
        }
        self.reset_with_cause(ResetCause::RunPin);
        if matches!(old, Dormant::Held(Held { cold: true, .. })) || lost {
            self.periph.vreg = Vreg::new();
        }
        if next != Dormant::Running {
            self.periph.xosc.power = next;
        }
    }

    fn reset_with_cause(&mut self, cause: ResetCause) {
        match cause {
            ResetCause::RunPin => {
                self.periph.watchdog.reset_run(self.current_tick.0);
                self.periph.psm = Psm::new();
                self.periph.vreg.reset_run();
                self.apply_reset_domains(ALL_DOMAINS, ALL_RESETS, false);
            }
            ResetCause::WatchdogTimer | ResetCause::WatchdogForce => {
                let domains = self.periph.psm.watchdog_reset_domains();
                let peripherals = if domains & (1 << 3) != 0 {
                    ALL_RESETS
                } else {
                    self.periph.resets.assert_watchdog_selected()
                };
                self.apply_reset_domains(domains, peripherals, true);
            }
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn watchdog_reset(&mut self) {
        let cause = self.periph.watchdog.fire(self.current_tick.0);
        self.reset_with_cause(match cause {
            WatchdogCause::Timer => ResetCause::WatchdogTimer,
            WatchdogCause::Force => ResetCause::WatchdogForce,
        });
    }

    /// FRCE_OFF or an earlier stage put these in reset.
    pub(super) fn enter_psm_stages(&mut self, stages: u32) {
        let peripherals = if stages & 1 << 3 != 0 { ALL_RESETS } else { 0 };
        self.apply_reset_domains(stages, peripherals, true);
    }

    #[cold]
    #[inline(never)]
    fn apply_reset_domains(&mut self, domains: u32, peripherals: u32, watchdog: bool) {
        self.periph.pwm.end_lazy(self.current_tick.0);
        let now = self.current_tick;
        if let Some(store) = &mut self.lenient_mmio {
            store.clear_values();
        }
        let p = &mut self.periph;
        if domains & 1 != 0 {
            p.rosc.reset(p.sys_clock.time(now.0));
        }
        if domains & (1 << 1) != 0 {
            p.xosc = Xosc::new();
        }
        if domains & (1 << 2) != 0 {
            let external = p.clocks.gpin;
            p.clocks = Clocks::new();
            p.clocks.gpin = external;
            p.uart_clock_refresh_at = None;
            p.sys_clock.reset();
        }
        if domains & (1 << 3) != 0 {
            p.resets = Resets::new();
        }
        if domains & (1 << 4) != 0 {
            self.bus.reset_banks();
        }
        if domains & (1 << 12) != 0 {
            Self::reset_stub(p, 0x1800_0000);
            if p.rom_flash {
                p.qspi
                    .reset_ssi(self.bus.flash_storage_mut().as_mut_slice());
            }
            p.qspi.reset_xip_ctrl();
        }
        if domains & (1 << 13) != 0 && watchdog {
            p.vreg.reset_psm_domain();
        }
        if domains & (1 << 14) != 0 {
            p.sio = Sio::new();
            self.effects.gpio_dirty = true;
        }
        if peripherals & (1 << 0) != 0 {
            p.adc.reset_keep_host_inputs();
        }
        if peripherals & (1 << 1) != 0 {
            p.busctrl = Default::default();
        }
        if peripherals & (1 << 2) != 0 {
            self.dma = DmaController::new();
        }
        if peripherals & (1 << 3) != 0 {
            p.i2c0 = I2c::new();
            p.i2c_bus.reset_controller(0, now.0);
        }
        if peripherals & (1 << 4) != 0 {
            p.i2c1 = I2c::new();
            p.i2c_bus.reset_controller(1, now.0);
        }
        if peripherals & (1 << 5) != 0 {
            let pads = p.io_bank0.pads.clone();
            p.io_bank0 = IoBank0::new(0x4001_4000, 30);
            p.io_bank0.pads = pads;
            self.effects.gpio_dirty = true;
        }
        if peripherals & (1 << 6) != 0 {
            p.qspi
                .reset_io(now.0, self.bus.flash_storage_mut().as_mut_slice());
        }
        if peripherals & (1 << 9) != 0 {
            p.qspi.reset_pads();
        }
        if peripherals & (1 << 8) != 0 {
            Self::reset_bank0_pads(p);
            self.effects.gpio_dirty = true;
        }
        if peripherals & (1 << 10) != 0 {
            p.pio0 = PioBlock::new();
            self.effects.gpio_dirty = true;
        }
        if peripherals & (1 << 11) != 0 {
            p.pio1 = PioBlock::new();
            self.effects.gpio_dirty = true;
        }
        if peripherals & (1 << 12) != 0 {
            p.pll_sys = Pll::new(0x4002_8000);
        }
        if peripherals & (1 << 13) != 0 {
            p.pll_usb = Pll::new(0x4002_c000);
        }
        if peripherals & (1 << 14) != 0 {
            p.pwm = Pwm::new();
            self.effects.gpio_dirty = true;
        }
        if peripherals & (1 << 15) != 0 {
            p.rtc.reset_at(Tick(p.sys_clock.time(now.0)));
        }
        if peripherals & (1 << 16) != 0 {
            p.spi0 = Spi::new();
            p.refresh_spi_due();
        }
        if peripherals & (1 << 17) != 0 {
            p.spi1 = Spi::new();
            p.refresh_spi_due();
        }
        if peripherals & (1 << 18) != 0 {
            p.syscfg.reset();
        }
        p.refresh_gates(now.0);
        if peripherals & (1 << 21) != 0 {
            p.timer.reset_at(now);
        }
        if peripherals & (1 << 22) != 0 {
            p.uart0.reset_keep_host_state();
        }
        if peripherals & (1 << 23) != 0 {
            p.uart1.reset_keep_host_state();
        }
        if peripherals & (1 << 24) != 0 {
            p.reset_usb(now.0);
        }
        if domains & ((1 << 1) | (1 << 2)) != 0 || peripherals & ((1 << 12) | (1 << 13)) != 0 {
            p.refresh_sys_clock(now.0);
            p.update_uart_clock(now.0);
            p.schedule_usb(now.0);
        }
        let mut usb_boot = false;
        if domains & (1 << 15) != 0 {
            self.core0 = Core::new(true);
            if !watchdog {
                self.core_debug[0] = crate::core_debug::CoreDebugRegs::new();
                self.fpb = crate::core_debug::Rp2040FpbUnit::new();
                self.debug_halted[0] = false;
            }
            self.skip_bp_once[0] = false;
            self.pending_exception_entry[0] = false;
            self.halted = false;
            self.halt_reason = None;
            self.lockup_report = None;
            let scratch_magic = watchdog && !p.rom_flash && p.watchdog.scratch(4) == 0xb007_c0d3;
            if scratch_magic {
                p.watchdog.set_scratch(4, 0);
            }
            let vector = (scratch_magic
                && p.watchdog.scratch(5) == p.watchdog.scratch(7) ^ 0x4ff8_3f2d)
                .then(|| (p.watchdog.scratch(7) & !1, p.watchdog.scratch(6)));
            if let crate::bootrom::BootMode::RomFlash(rom) = &self.boot_mode {
                self.core0.cpu.sp_main = rom.initial_sp();
                self.core0.cpu.pc = rom.reset_pc();
            } else if let Some((pc, sp)) =
                vector.filter(|v| v.0 != crate::bootrom::direct::USB_BOOT)
            {
                self.core0.cpu.sp_main = sp;
                self.core0.cpu.pc = pc;
            } else if let Some(params) = self
                .boot_params
                .as_ref()
                .filter(|_| vector.is_none() && !p.bootsel)
            {
                p.direct_adc_pads(self.errata);
                self.core0.cpu.pc = params.entry_point;
                self.core0.cpu.sp_main = params.initial_sp;
                self.core0.scs.write(0xE000_ED08, params.vtor, now.0);
            } else {
                // §2.8.1: BOOTSEL is held, or the flash has no program.
                usb_boot = true;
            }
        }
        p.sync_qspi();
        self.bus.set_xip_gate(
            !p.qspi.needs_lookup()
                && (!p.rom_flash
                    || p.qspi.readiness() == mimop_rp_common::dw_apb_ssi::XipReadiness::Ready),
        );
        if domains & (1 << 16) != 0 {
            self.core1 = Core::new(false);
            self.boot_protocol = Core1BootProtocol::new();
            self.rom_send = None;
            if !watchdog {
                self.core_debug[1] = crate::core_debug::CoreDebugRegs::new();
                self.debug_halted[1] = false;
            }
            self.skip_bp_once[1] = false;
            self.pending_exception_entry[1] = false;
            self.enter_core1_rom_wait();
        } else if domains & (1 << 14) != 0 && self.rom_send.is_some() {
            // An SIO-only reset empties core 0's RX FIFO under a ROM write
            // that was blocked on it.
            self.run_core1_rom();
        }
        if usb_boot {
            self.start_usb_boot();
        }
        self.refresh_protection();
        self.select_sleep();
        self.refresh_watchdog_debug_pause();
        self.effects = StepEffects {
            gpio_dirty: true,
            inputs_known_until: self.effects.inputs_known_until,
            ..StepEffects::default()
        };
        self.batch_dma_escaped = false;
        self.poll_ff_armed = false;
        self.poll_ff_backoff = PollFfBackoff {
            pc: u32::MAX,
            skip: 0,
            backoff: 0,
        };
        self.poll_lap_cache.lap = None;
        if domains & ((1 << 15) | (1 << 16)) != 0 {
            self.flush_code_caches();
            self.periph.sio.fifo.mark_settle_needed();
        }
        self.bus.reset_banks();
        self.resolve_gpio();
        self.refresh_system_deadline();
        let pin_levels = self.gpio_pin_level();
        self.periph.sio.gpio.set_input(pin_levels);
        self.periph
            .spi_bus
            .pads(&self.periph.io_bank0, pin_levels.into());
    }

    pub(super) fn reset_bank0_pads(p: &mut Peripherals) {
        Self::reset_stub(p, 0x4001_c000);
        for pin in 0..30 {
            p.io_bank0.pads.configure(pin, 0x56, 0, 0, 0);
        }
    }

    fn reset_stub(periph: &mut Peripherals, address: u32) {
        if let Some(stub) = periph.stubs.iter_mut().find(|stub| stub.contains(address)) {
            *stub = crate::stubs::create_all_stubs()
                .into_iter()
                .find(|replacement| replacement.contains(address))
                .unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimop::arm::core_debug::dhcsr;
    use mimop::bus::BusAccessor;

    #[test]
    fn watchdog_keeps_debug_domain_but_run_pin_clears_it() {
        let mut sys = Rp2040System::new();
        sys.set_boot_params(0x2000_0000, 0x2000_4000, 0);
        sys.periph
            .psm
            .write(8, (1 << 15) | (1 << 16), WriteKind::Normal);
        sys.core_debug[0].write_dhcsr(0xa05f_0000 | dhcsr::C_DEBUGEN | dhcsr::C_HALT);
        sys.core_debug[0].write_demcr(1);
        sys.fpb.write_ctrl(3);
        sys.fpb.write_comp(0, 0x2000_0101);
        self::DebugTarget::halt(&mut sys, 0);
        sys.periph.watchdog.write(0, 1 << 31, WriteKind::Set, 0);
        sys.watchdog_reset();
        assert_eq!(sys.core0.cpu.pc, 0x2000_0000);
        assert_eq!(sys.core_debug[0].read_dhcsr(true, false) & 3, 3);
        assert_eq!(sys.core_debug[0].read_demcr(), 1);
        assert_eq!(sys.fpb.read_ctrl() & 3, 1);
        assert_eq!(sys.fpb.read_comp(0), Some(0x101));
        assert!(sys.debug_halted[0]);
        sys.run_pin_reset();
        assert_eq!(sys.core_debug[0].read_dhcsr(false, false) & 3, 0);
        assert_eq!(sys.core_debug[0].read_demcr(), 0);
        assert_eq!(sys.fpb.read_ctrl() & 3, 0);
        assert_eq!(sys.fpb.read_comp(0), Some(0));
        assert!(!sys.debug_halted[0]);
    }

    #[test]
    fn usb_dpram_survives_resets_usbctrl() {
        let mut sys = Rp2040System::new();
        sys.periph.usb.write_word(0x5010_0000, 0x1234_5678);
        sys.periph.psm.write(8, 1 << 3, WriteKind::Normal);
        sys.periph.watchdog.write(0, 1 << 31, WriteKind::Set, 0);
        sys.watchdog_reset();
        assert_eq!(sys.periph.usb.word(0x5010_0000), Some(0x1234_5678));
    }

    #[test]
    fn run_pin_clears_reset_domain_execution_and_irq_state() {
        let mut sys = Rp2040System::new();
        // RP2040 §2.14.3 includes BUSCTRL in the peripheral reset domain.
        sys.periph
            .busctrl
            .write(0, 1, mimop_rp_common::write_kind::WriteKind::Normal);
        assert_eq!(sys.periph.busctrl.read(0), 1);
        sys.set_boot_params(0x2000_0000, 0x2000_4000, 0x2000_0000);
        sys.bus
            .write32(&MasterId::Cpu0, 0x2000_0100, 0x1234_5678)
            .unwrap();
        sys.core0.scs.nvic.set_pending(0);
        sys.pending_exception_entry[0] = true;
        sys.core1.set_running(true);
        sys.core1.scs.nvic.set_pending(1);
        sys.periph.timer.write(sys.current_tick, 0x10, 10);
        sys.current_tick = Tick(375);
        sys.run_pin_reset();
        assert_eq!(sys.periph.busctrl.read(0), 0);
        assert_eq!(sys.current_tick, Tick(375));
        assert_eq!(sys.bus.peek_read32(0x2000_0100), Some(0x1234_5678));
        assert_eq!(sys.core0.scs.nvic.pending(), 0);
        assert!(!sys.pending_exception_entry[0]);
        assert!(!sys.core1.is_running());
        assert_eq!(sys.core1.scs.nvic.pending(), 0);
        assert!(!sys.periph.timer.has_armed_alarms());
        assert_eq!(sys.periph.timer.debug_read(sys.current_tick, 0x28), 0);
        assert_eq!(sys.core0.cpu.pc, 0x2000_0000);
    }

    #[test]
    fn watchdog_xosc_reset_refreshes_uart_reference_clock() {
        let mut sys = Rp2040System::new();
        let now = 10_000_000;
        sys.current_tick = Tick(now);
        sys.periph.xosc.write(0, 0xfab_aa0, WriteKind::Normal, 0);
        sys.periph
            .clocks
            .write(0x48, (1 << 11) | (4 << 5), WriteKind::Normal);
        sys.periph.update_uart_clock(now);
        for (offset, value) in [(0x24, 1), (0x2c, 0x60), (0x30, 0x301)] {
            sys.periph.uart0.write(offset, value);
        }
        let on_xosc = sys.periph.uart0.tx_line_config();
        // FRCE_ON.CLOCKS stops the cascade: only XOSC restarts, and clk_peri
        // must stop following the oscillator that is no longer stable.
        sys.periph.psm.write(0, 1 << 2, WriteKind::Normal);
        sys.periph.psm.write(8, 1 << 1, WriteKind::Normal);
        sys.periph.watchdog.write(0, 1 << 31, WriteKind::Set, now);
        sys.watchdog_reset();
        for (offset, value) in [(0x24, 1), (0x2c, 0x60), (0x30, 0x301)] {
            sys.periph.uart0.write(offset, value);
        }
        assert_ne!(sys.periph.uart0.tx_line_config(), on_xosc);
    }

    #[test]
    fn sio_only_reset_completes_a_blocked_rom_write() {
        let mut sys = Rp2040System::new();
        sys.periph.sio.fifo.drain_rx(0);
        for i in 0..8 {
            sys.periph.sio.fifo.push_rx(0, i + 1);
        }
        // Core 1 re-enters the ROM wait with core 0's RX FIFO full.
        sys.apply_reset_domains(1 << 16, 0, true);
        assert!(sys.rom_send.is_some());
        sys.apply_reset_domains(1 << 14, 0, true);
        assert!(sys.rom_send.is_none());
        assert_eq!(sys.periph.sio.fifo.peek_rd(0), Some(0));
        sys.step_one();
    }

    #[test]
    fn watchdog_proc0_reset_drops_pending_exception_without_resetting_timer() {
        let mut sys = Rp2040System::new();
        sys.periph.psm.write(8, 1 << 15, WriteKind::Normal);
        sys.periph.timer.write(sys.current_tick, 0x38, 1);
        sys.core0.scs.nvic.set_pending(0);
        sys.pending_exception_entry[0] = true;
        sys.periph.watchdog.write(0, 1 << 31, WriteKind::Set, 0);
        sys.watchdog_reset();
        assert_eq!(sys.core0.scs.nvic.pending(), 0);
        assert!(!sys.pending_exception_entry[0]);
        assert_eq!(sys.periph.timer.debug_read(sys.current_tick, 0x38), 1);
    }

    #[test]
    fn watchdog_proc0_reset_relatches_high_fifo_irq() {
        let mut sys = Rp2040System::new();
        for (i, instruction) in [0x46c0u16, 0x6008, 0x6008, 0x6008, 0xe7fe]
            .into_iter()
            .enumerate()
        {
            sys.bus
                .sram_mut()
                .load(0x2000_0000 + 2 * i as u32, &instruction.to_le_bytes());
        }
        sys.set_boot_params(0x2000_0000, 0x2000_4000, 0);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.core0.cpu.sp_main = 0x2000_4000;
        assert_eq!(sys.periph.sio.fifo.peek_rd(0), Some(0));
        sys.step_one();
        assert_ne!(sys.core0.scs.nvic.pending() & (1 << 15), 0);
        for (address, value) in [
            (0x4001_0000, 1 << 16),
            (0x4001_0008, 1 << 15),
            (0x4005_8000, 1 << 31),
        ] {
            sys.core0.cpu.r[0] = value;
            sys.core0.cpu.r[1] = address;
            sys.step_one();
        }
        assert_eq!(sys.periph.psm.read(0), 1 << 16);
        assert_eq!(sys.periph.psm.read(8), 1 << 15);
        assert_ne!(sys.periph.watchdog.read(8, sys.current_tick.0) & 2, 0);
        for _ in 0..4 {
            sys.step_one();
        }
        assert_eq!(sys.periph.sio.fifo.irq_lines() & 1, 1);
        assert_ne!(sys.core0.scs.nvic.pending() & (1 << 15), 0);
    }
}

// RP2040 §2.12. The power-on reset latch includes a brown-out.
#[test]
fn brownout_reset_latch() {
    let mut sys = Rp2040System::new();
    sys.run_pin_reset();
    sys.periph.vreg.write(4, 0, WriteKind::Normal);
    sys.inject_brownout();
    assert_eq!(sys.periph.vreg.read(8), 1 << 16);
    sys.periph.vreg.write(4, 1, WriteKind::Normal);
    sys.inject_brownout();
    assert_eq!(sys.periph.vreg.read(8), 1 << 8);
}
