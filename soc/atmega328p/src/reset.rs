//! Warm reset of the ATmega328P at reset release (datasheet §11: every I/O
//! register returns to its initial value; SRAM and r0-r31 are not
//! initialised). The CPU waits for oscillator and reset start-up (§9).

use crate::system::Atmega328pSystem;
use crate::watchdog::{MCUSR_BORF, MCUSR_EXTRF, MCUSR_PORF, MCUSR_WDRF};

/// Warm reset source; selects the MCUSR flag it latches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AvrResetCause {
    /// RESET pin pulse (MCUSR.EXTRF).
    External,
    /// Watchdog system reset (MCUSR.WDRF).
    Watchdog,
    /// A supply voltage below the level of the detector (MCUSR.BORF).
    BrownOut,
    /// A supply voltage below the power-on threshold (MCUSR.PORF).
    PowerOn,
}

impl Atmega328pSystem {
    pub(crate) fn debugwire_enabled(&self) -> bool {
        let f = &self.flash_controller.fuses;
        f.high & 0x40 == 0 && f.lock & 0x3f == 0x3f
    }

    /// Pulse the RESET pin at the current boundary.
    pub fn external_reset(&mut self) {
        let f = &self.flash_controller.fuses;
        if f.high & 0x80 == 0 || self.debugwire_enabled() {
            return;
        }
        self.reset_with_cause(AvrResetCause::External);
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn reset_with_cause(&mut self, cause: AvrResetCause) {
        debug_assert_eq!(self.periph_lag, 0);
        self.flash_controller.reset();
        self.cpu.pc = self.flash_controller.reset_pc();
        self.cpu.sreg = 0;
        self.cpu.sp = 0x08ff;
        self.cpu.wdr_pending = false;
        self.gpio.reset();
        self.usart0.reset();
        self.timer0.reset();
        self.timer1.reset();
        self.timer2.reset();
        self.adc.reset();
        self.ac.reset();
        self.spi.reset();
        self.gpio.portb.connect(self.spi.pins());
        self.gpio.portd.connect(self.usart0.pins());
        self.twi.reset();
        self.gpio.portc.connect(self.twi.pins());
        self.silicon.twdr_tick = None;
        self.eeprom.reset();
        self.extint.reset(
            self.gpio.portb.read_pin(),
            self.gpio.portc.read_pin(),
            self.gpio.portd.read_pin(),
        );
        self.wdt.reset(match cause {
            AvrResetCause::External => MCUSR_EXTRF,
            AvrResetCause::Watchdog => MCUSR_WDRF,
            AvrResetCause::BrownOut => MCUSR_BORF,
            AvrResetCause::PowerOn => MCUSR_PORF,
        });
        self.bus.reset(&self.cpu.r);
        self.timer1_tcnt_h_snap = 0;
        self.timer1_icr_h_snap = 0;
        self.adc_result_snap = 0;
        self.spi_spsr_snap = self.spi.observable_status();
        self.halted = false;
        self.halt_reason = None;
        let old = self.sys_clk_hz();
        self.power = crate::system::Power::after_reset(self.power.supply);
        self.init_clock(old, true);
        self.irq_inhibit = false;
    }
}

#[cfg(test)]
mod tests {
    use crate::bus::AvrBusCtx;
    use crate::system::Atmega328pSystem;
    use crate::timer::TimerBase;
    use crate::watchdog::{MCUSR_EXTRF, MCUSR_PORF, MCUSR_WDRF};
    use crate::{
        adc::AvrAdc,
        analog_comparator::AvrAnalogComparator,
        eeprom::AvrEeprom,
        extint::AvrExtInt,
        gpio::AvrGpio,
        spi::AvrSpi,
        timer::{Timer8, Timer16},
        twi::AvrTwi,
        usart::AvrUsart,
        watchdog::AvrWatchdog,
    };
    use mimop::assert_dsl::MemWidth;
    use mimop::bus::BusAccessor;
    use mimop::time::Tick;

    #[test]
    fn external_reset_restores_io_and_retains_sram_registers_and_inputs() {
        let mut sys = Atmega328pSystem::new();
        sys.gpio.portd.set_host_input(0xff, 0x40);
        sys.cpu.r[3] = 0x5a;
        sys.bus.write8(&AvrBusCtx, 0x100, 0xa5).unwrap();
        let words = [
            0xef0f_u16, 0xb904, 0xb905, 0xe008, 0x9300, 0x00c1, 0xe001, 0x9300, 0x0045,
        ];
        let flash: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        sys.load_flash(0, &flash);
        for _ in 0..7 {
            sys.step_one();
        }
        sys.gpio.portb.set_ddr(0xff);
        sys.gpio.portb.set_port(0xa5);
        sys.timer0.io_write(TimerBase::Timer0, 0x45, 1);
        sys.timer1.io_write(0x81, 1);
        sys.timer2.io_write(TimerBase::Timer2, 0xb1, 1);
        sys.usart0.io_write(0xc1, 8);
        sys.spi.io_write(0x4c, 0x50);
        sys.adc.io_write(0x7a, 0x87);
        sys.extint.io_write(0x6b, 0x3f);
        sys.bus.io_write(0x3e, 0xa5);
        sys.bus.io_write(0x53, 0xff);
        sys.external_reset();
        let mut fresh = Atmega328pSystem::new();
        fresh.gpio.portd.set_host_input(0xff, 0x40);
        fresh.load_flash(0, &flash);
        for addr in 0x20..=0xff {
            if addr == 0x54 {
                continue;
            }
            assert_eq!(
                sys.read_memory_u64(addr, MemWidth::U8),
                fresh.read_memory_u64(addr, MemWidth::U8),
                "I/O {addr:#x}"
            );
        }
        assert_eq!(sys.wdt.mcusr(), (1 << MCUSR_PORF) | (1 << MCUSR_EXTRF));
        assert_eq!(sys.cpu.r[3], 0x5a);
        assert_eq!(sys.cpu.r[16], 1);
        assert_eq!(sys.read_memory_u64(0x100, MemWidth::U8), Some(0xa5));
        assert_eq!((sys.cpu.pc, sys.cpu.sreg, sys.cpu.sp), (0, 0, 0x8ff));
    }

    #[test]
    fn watchdog_reset_clears_peripherals_and_external_reset_keeps_wdrf_override() {
        let mut sys = Atmega328pSystem::new();
        sys.timer0.tccrb = 1;
        sys.usart0.io_write(0xc1, 1 << 3);
        sys.wdt.set_timeout_cycles(0, 6);
        sys.wdt_system_reset();
        assert_eq!(sys.timer0.tccrb, 0);
        assert_eq!(sys.usart0.io_read(0xc1), Some(0));
        assert_ne!(sys.wdt.mcusr() & (1 << MCUSR_WDRF), 0);
        sys.external_reset();
        assert!(sys.wdt.reset_mode());
        assert_eq!(sys.wdt.countdown(), 6);
    }

    #[test]
    fn peripheral_reset_retains_only_host_state_and_config() {
        let mut gpio = AvrGpio::default();
        gpio.portd.set_host_input(0x40, 0x40);
        gpio.portd.set_ddr(0xff);
        gpio.portd.set_port(0xff);
        gpio.reset();
        assert_eq!(gpio.portd.ddr(), 0);
        assert_eq!(gpio.portd.port(), 0);
        assert_eq!(gpio.portd.read_pin(), 0x40);

        let mut usart = AvrUsart::new();
        usart.set_rx_baud_override(Some(9600));
        usart.io_write(0xc1, 0x18);
        usart.io_write(0xc6, b'X');
        usart.inject_rx(b'Y');
        usart.inject_rx_after_frame(b'Z');
        assert_eq!(usart.pending_rx_len(), 1);
        usart.advance(usart.frame_cycles());
        usart.io_write(0xc6, b'W');
        usart.reset();
        assert!(usart.tick_idle(), "a reset stops the transmitter");
        assert_eq!(usart.drain_tx(), vec![b'X']);
        assert_eq!(usart.rx_baud_override(), Some(9600));
        assert_eq!(usart.io_read(0xc0), Some(0x20));
        assert_eq!(usart.io_read(0xc1), Some(0));
        assert_eq!(usart.io_read(0xc2), Some(6));
        assert_eq!(usart.io_read(0xc6), Some(0));
        assert_eq!(usart.pending_rx_len(), 0);
        assert!(usart.tick_idle());

        let mut timer0 = Timer8::new();
        timer0.tccrb = 1;
        timer0.advance(5);
        timer0.reset();
        assert_eq!(timer0.io_read(TimerBase::Timer0, 0x45), Some(0));
        assert_eq!(timer0.tcnt, 0);
        let mut timer2 = Timer8::new_timer2();
        timer2.tccrb = 2;
        timer2.advance(3);
        timer2.reset();
        timer2.tccrb = 2;
        timer2.advance(8);
        assert_eq!(timer2.tcnt, 1);
        let mut timer1 = Timer16::new();
        timer1.tccrb = 1;
        timer1.advance(5);
        timer1.reset();
        assert_eq!(timer1.tcnt, 0);
        assert_eq!(timer1.io_read_raw(0x81), Some(0));

        let mut adc = AvrAdc::new();
        adc.set_channel_input_mv(0, 1100);
        adc.io_write(0x7c, 0xc0);
        adc.io_write(0x7a, 0xc7);
        adc.reset();
        assert_eq!(adc.io_read_raw(0x7c), Some(0));
        assert_eq!(adc.io_read_raw(0x7a), Some(0));
        adc.io_write(0x7c, 0x40);
        adc.io_write(0x7a, 0xc7);
        adc.advance(4000);
        assert_eq!(adc.observable_result(), 225);

        let mut ac = AvrAnalogComparator::new();
        ac.set_ain0_mv(3000);
        ac.set_ain1_mv(1000);
        ac.io_write(0x50, 0x08);
        ac.reset();
        assert_eq!(ac.io_read_raw(0x50), Some(0x20));
        assert!(!ac.tick(false, false, None));
        assert_eq!(ac.io_read_raw(0x50), Some(0x20));

        let mut spi = AvrSpi::new();
        spi.io_write(0x4c, 0x50);
        spi.io_write(0x4e, 0x12);
        spi.reset();
        assert_eq!(spi.io_read_raw(0x4c), Some(0));
        assert_eq!(spi.io_read_raw(0x4d), Some(0));
        assert_eq!(spi.io_read_raw(0x4e), Some(0));
        assert!(!spi.is_transferring());

        let mut twi = AvrTwi::new();
        twi.set_action_cycles(3);
        twi.io_write(0xbc, 0x04);
        twi.reset();
        for (addr, value) in [
            (0xb8, 0),
            (0xb9, 0xf8),
            (0xba, 0xfe),
            (0xbb, 0xff),
            (0xbc, 0),
            (0xbd, 0),
        ] {
            assert_eq!(twi.io_read_raw(addr), Some(value));
        }
        assert!(!twi.is_busy());

        let mut extint = AvrExtInt::new();
        extint.io_write(0x3d, 0xff);
        extint.io_write(0x69, 0xff);
        extint.reset(0, 0, 0);
        for addr in [0x3b, 0x3c, 0x3d, 0x68, 0x69, 0x6b, 0x6c, 0x6d] {
            assert_eq!(extint.io_read_raw(addr), Some(0));
        }
    }

    #[test]
    fn eeprom_write_completes_after_reset_without_ready_interrupt() {
        let mut ee = AvrEeprom::new();
        ee.set_write_cycles(8);
        ee.io_write(0x41, 7);
        ee.io_write(0x40, 0x5a);
        ee.io_write(0x3f, 1 << 2);
        ee.io_write(0x3f, (1 << 3) | (1 << 1));
        assert!(ee.is_busy());
        ee.advance(3);
        ee.reset();
        assert_eq!(ee.io_read_raw(0x3f), Some(1 << 1));
        assert_eq!(ee.io_read_raw(0x40), Some(0));
        assert_eq!(ee.io_read_raw(0x41), Some(7));
        ee.advance(5);
        assert_eq!(ee.cell(7), 0x5a);
        assert!(!ee.pending_irq());
    }

    #[test]
    fn external_reset_without_wdrf_stops_watchdog() {
        let mut wdt = AvrWatchdog::new();
        wdt.set_timeout_cycles(0, 5);
        wdt.io_write(0x60, 1 << 6);
        wdt.reset(MCUSR_EXTRF);
        assert_eq!(wdt.wdtcsr(), 0);
        assert_eq!(wdt.countdown(), 0);
        assert_eq!(wdt.mcusr(), (1 << MCUSR_PORF) | (1 << MCUSR_EXTRF));
    }

    #[test]
    fn run_until_and_reference_agree_across_watchdog_resets() {
        for timeout in [3, 7, 13, 25] {
            let mut fast = Atmega328pSystem::new();
            fast.load_flash(0, &0xcfffu16.to_le_bytes());
            fast.wdt.set_timeout_cycles(0, timeout);
            fast.wdt_system_reset();
            let mut reference = Atmega328pSystem::new();
            reference.load_flash(0, &0xcfffu16.to_le_bytes());
            reference.wdt.set_timeout_cycles(0, timeout);
            reference.wdt_system_reset();
            fast.run_until(Tick(100));
            while reference.current_tick < Tick(100) {
                reference.step_one_reference();
            }
            assert_eq!(
                fast.debug_state_fingerprint(),
                reference.debug_state_fingerprint(),
                "timeout {timeout}"
            );
        }
    }

    #[test]
    fn watchdog_deadline_matches_reference_on_io_and_irq_entry() {
        for irq_entry in [false, true] {
            let mut fast = Atmega328pSystem::new();
            // OUT DDRB, r16 followed by a tight loop exercises an I/O window.
            fast.load_flash(0, &0xb904u16.to_le_bytes());
            fast.load_flash(2, &0xcfffu16.to_le_bytes());
            fast.cpu.r[16] = 0xff;
            fast.wdt
                .set_timeout_cycles(0, if irq_entry { 3 } else { 9 });
            fast.wdt_system_reset();
            if irq_entry {
                fast.cpu.sreg = 0x80;
                fast.timer0.timsk = 1;
                fast.timer0.tifr = 1;
            }
            let mut reference = Atmega328pSystem::new();
            reference.load_flash(0, &0xb904u16.to_le_bytes());
            reference.load_flash(2, &0xcfffu16.to_le_bytes());
            reference.cpu.r[16] = 0xff;
            reference
                .wdt
                .set_timeout_cycles(0, if irq_entry { 3 } else { 9 });
            reference.wdt_system_reset();
            if irq_entry {
                reference.cpu.sreg = 0x80;
                reference.timer0.timsk = 1;
                reference.timer0.tifr = 1;
            }
            fast.run_until(Tick(100));
            while reference.current_tick < Tick(100) {
                reference.step_one_reference();
            }
            assert_eq!(
                fast.debug_state_fingerprint(),
                reference.debug_state_fingerprint()
            );
        }
    }

    #[test]
    fn external_reset_recovers_halted_model() {
        let mut sys = Atmega328pSystem::new();
        sys.load_flash(0, &[0, 0]);
        sys.halted = true;
        sys.halt_reason = Some("test halt".into());
        sys.external_reset();
        assert!(!sys.halted);
        assert!(sys.halt_reason.is_none());
        assert!(sys.step_one().is_some());
    }

    #[test]
    fn external_reset_restarts_periodic_trace_at_reset_release_tick() {
        fn program(sys: &mut Atmega328pSystem) {
            // LDI r16, 0xff; OUT DDRB, r16; OUT PORTB, r16; RJMP -1.
            let words = [0xef0f_u16, 0xb904, 0xb905, 0xcfff];
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            sys.load_flash(0, &bytes);
        }
        for use_window in [false, true] {
            let mut warm = Atmega328pSystem::new();
            let mut fresh = Atmega328pSystem::new();
            program(&mut warm);
            program(&mut fresh);
            warm.run_until(Tick(31));
            warm.external_reset();
            warm.run_until(Tick(
                warm.current_tick.0 + u64::from(warm.reset_remaining()),
            ));
            let release = warm.current_tick.0;
            for elapsed in 1..=24 {
                if use_window {
                    warm.run_until(Tick(release + elapsed));
                    fresh.run_until(Tick(elapsed));
                } else {
                    warm.step_one();
                    fresh.step_one();
                }
                assert_eq!(warm.current_tick.0 - release, fresh.current_tick.0);
                assert_eq!(warm.gpio.output_bitmask(), fresh.gpio.output_bitmask());
                assert_eq!(warm.cpu.pc, fresh.cpu.pc);
            }
        }
    }

    #[test]
    fn external_reset_with_sticky_wdrf_restarts_the_reset_loop() {
        let mut sys = Atmega328pSystem::new();
        sys.load_flash(0, &0xcfffu16.to_le_bytes());
        sys.wdt.set_timeout_cycles(0, 6);
        sys.wdt_system_reset();
        sys.external_reset();
        let release = u64::from(sys.reset_remaining());
        sys.run_until(Tick(release));
        assert_eq!(sys.wdt.countdown(), 6);
        for _ in 0..3 {
            sys.step_one();
        }
        assert_eq!(sys.current_tick, Tick(release + 6));
        assert_eq!(sys.cpu.pc, 0);
        assert_eq!(sys.wdt.countdown(), 6);
    }
}

// DS40002061B §§11.3.2, 25.3 and 25.5. The dW pin cannot also reset the CPU.
#[test]
fn debugwire_owns_reset_when_unlocked() {
    let mut s = Atmega328pSystem::new();
    s.cpu.pc = 123;
    s.flash_controller.fuses.high &= !0x40;
    s.external_reset();
    assert_eq!(s.cpu.pc, 123);
    s.flash_controller.fuses.lock = 0xfc;
    s.external_reset();
    assert_eq!(s.cpu.pc, 0);
    s.cpu.pc = 123;
    s.flash_controller.fuses.high &= !0x80;
    s.external_reset();
    assert_eq!(s.cpu.pc, 123);
}

// DS40002061B §§25.3–25.5. BREAK requires an enabled on-chip debugger.
#[test]
fn debugwire_software_breakpoint() {
    for (high, lock, enabled) in [(0xff, 0xff, false), (0xbf, 0xfc, false), (0xbf, 0xff, true)] {
        for batch in [false, true] {
            let mut s = Atmega328pSystem::new();
            s.flash_controller.fuses.high = high;
            s.flash_controller.fuses.lock = lock;
            s.load_flash(0, &[0x98, 0x95, 0xff, 0xcf]);
            if batch {
                s.run_until(mimop::time::Tick(10));
            } else {
                s.step_one();
            }
            assert_eq!(s.is_halted(), enabled);
            if enabled {
                assert_eq!(s.halt_reason(), Some("debugWIRE BREAK"));
            }
        }
    }
}
