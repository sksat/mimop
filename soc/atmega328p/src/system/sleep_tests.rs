use super::*;

const MODES: [u8; 6] = [0, 1, 2, 3, 6, 7];

fn program(smcr: u8) -> Atmega328pSystem {
    let mut s = Atmega328pSystem::new();
    s.cpu.r[16] = smcr;
    // OUT SMCR,r16 / SLEEP / INC r17 / RJMP .
    s.load_flash(0, &[3, 0xbf, 0x88, 0x95, 0x13, 0x95, 0xff, 0xcf]);
    s.step_one().unwrap();
    assert_eq!(s.io_view(0x53), smcr & 15);
    s
}

#[test]
fn enabled_sources_and_startup() {
    for mode in MODES {
        for source in 0..14 {
            let mut s = program(0xf1 | mode << 1);
            s.cpu.sreg = 128;
            let delay = match mode {
                2 | 3 => 16384,
                6 | 7 => 6,
                _ => 0,
            };
            let awake = match source {
                0 => {
                    s.extint.io_write(0x3d, 1);
                    true
                }
                1 => {
                    s.timer2.timsk = 1;
                    s.timer2.tifr = 1;
                    matches!(mode, 0 | 3 | 7)
                }
                2 => {
                    s.timer0.timsk = 1;
                    s.timer0.tifr = 1;
                    mode == 0
                }
                3 => {
                    s.timer1.timsk = 1;
                    s.timer1.tifr = 1;
                    mode == 0
                }
                4 => {
                    s.eeprom.io_write(0x3f, 8);
                    mode <= 1
                }
                5 => {
                    s.extint.io_write(0x69, 1);
                    s.extint.io_write(0x3d, 1);
                    s.gpio.portd.set_host_input(4, 4);
                    mode == 0
                }
                6 => {
                    s.extint.io_write(0x68, 1);
                    s.extint.io_write(0x6b, 1);
                    s.gpio.portb.set_host_input(1, 1);
                    true
                }
                7 => {
                    s.timer2.tifr = 1;
                    false
                }
                8 => {
                    s.usart0.io_write(0xc1, 0x90);
                    s.push_uart_rx(42);
                    mode == 0
                }
                9 => {
                    s.spi.io_write(0x4c, 0xd0);
                    s.spi.io_write(0x4e, 0);
                    s.advance_spi(40, true);
                    mode == 0
                }
                10 => {
                    s.ac.io_write(0x50, 8);
                    s.ac.set_ain0_mv(500);
                    mode == 0
                }
                11 => {
                    s.flash_controller.arm(0x80, 1);
                    mode <= 1
                }
                12 => {
                    s.wdt.set_timeout_cycles(0, 1);
                    s.wdt.io_write(0x60, 64);
                    true
                }
                _ => {
                    s.twi.io_write(0xbc, 5);
                    s.twi.bus_error();
                    mode == 0
                }
            };
            // In Idle mode the pin change passes its synchronizer.
            let delay = delay + if (source, mode) == (6, 0) { 3 } else { 0 };
            s.step_one().unwrap();
            assert_eq!(s.cpu.pc, 2);
            s.run_until(Tick(6 + delay));
            assert_eq!(
                s.current_tick.0,
                6 + delay + if awake { 4 } else { 0 },
                "mode {mode} source {source}"
            );
            assert_eq!(s.cpu.r[17], 0);
            assert_eq!(s.cpu.sp, if awake { 0x8fd } else { 0x8ff });
            if source == 0 {
                assert_eq!(s.cpu.pc, 2);
                assert_eq!(s.bus.peek_u8(0x8fe), Some(2));
            }
        }
    }
}

#[test]
fn adc_start_and_frozen_io() {
    for mode in MODES {
        let mut s = program(mode * 2 + 1);
        s.adc.io_write(0x7a, 0x88);
        s.timer0.tccrb = 1;
        s.timer2.tccrb = 1;
        s.run_until(Tick(10));
        assert_eq!(s.adc.is_converting(), mode <= 1);
        assert_eq!(s.timer0.tcnt, if mode == 0 { 9 } else { 1 });
        assert_eq!(s.timer2.tcnt, if matches!(mode, 0 | 3 | 7) { 9 } else { 1 });
        s.run_until(Tick(200));
        assert_eq!(s.cpu.r[17], u8::from(mode <= 1));
        s.external_reset();
        assert_eq!(s.cpu.pc, 0);
        assert_eq!(s.io_view(0x53), 0);
    }
    let mut s = program(0xfe);
    s.run_until(Tick(3));
    assert_eq!(s.cpu.r[17], 1);
}

#[test]
fn restored_wake_matches_steps_and_windows() {
    use mimop::exec_observe::{ExecEvent, RecordingObserver};
    for mode in MODES {
        let mut s = program(mode * 2 + 1);
        s.cpu.sreg = 128;
        s.timer2.tccrb = 1;
        s.extint.io_write(0x3d, 2);
        s.gpio.portd.set_host_input(8, 8);
        let mut obs = RecordingObserver::default();
        s.step_one_observed(&mut obs).unwrap();
        s.run_until(Tick(123));
        s.gpio.portd.set_host_input(8, 0);
        s.run_until(Tick(125));
        let mut reference = s.fork().unwrap();
        let mut window = s.fork().unwrap();
        let mut chunk = 1;
        while s.sleep_mode().is_some() {
            s.step_one_observed(&mut obs).unwrap();
            reference.step_one_reference().unwrap();
            if s.current_tick.0 >= window.current_tick.0 + chunk || s.sleep_mode().is_none() {
                window.run_until(s.current_tick);
                assert_eq!(
                    s.debug_state_fingerprint(),
                    window.debug_state_fingerprint()
                );
                chunk = chunk * 2 + 1;
            }
        }
        assert_eq!(
            s.debug_state_fingerprint(),
            reference.debug_state_fingerprint()
        );
        assert_eq!(obs.events.len(), 2);
        assert!(matches!(
            obs.events[1],
            ExecEvent::ExceptionEntry {
                exception: 2,
                return_pc: 4,
                ..
            }
        ));
    }
}

#[test]
fn watchdog_reset_preempts_startup() {
    let mut s = program(5);
    s.wdt.set_timeout_cycles(0, 12);
    s.wdt.io_write(0x60, 0x18);
    s.wdt.io_write(0x60, 8);
    s.extint.io_write(0x3d, 1);
    s.run_until(Tick(13));
    assert_eq!(s.cpu.pc, 0);
    assert!(s.sleep_mode().is_none());
}

#[test]
fn disabled_timer_cannot_be_reprogrammed_or_wake_power_save() {
    let mut s = program(7);
    s.cpu.r[17] = 0xff;
    s.load_flash(2, &[0x10, 0x93, 0x64, 0, 0x10, 0x93, 0xb2, 0, 0x88, 0x95]);
    s.timer2.timsk = 1;
    s.timer2.tccrb = 1;
    s.run_until(Tick(100000));
    assert_eq!(s.io_view(0x64), 0xef);
    assert_eq!(s.timer2.tcnt, 2);
    assert!(s.waiting_external());
}

#[test]
fn external_edges_require_the_io_clock() {
    for mode in MODES {
        for index in 0..2 {
            let mut s = program(1 + mode * 2);
            let pin = 4 << index;
            s.gpio.portd.set_host_input(pin, 0);
            s.extint.io_write(0x69, 3 << (index * 2));
            s.extint.io_write(0x3d, 1 << index);
            s.run_until(Tick(100));
            s.gpio.portd.set_host_input(pin, pin);
            s.run_until(Tick(104));
            assert_eq!(s.sleep_mode().is_none(), mode == 0);
            assert_eq!(s.wake_vector(), (mode == 0).then_some(index + 1));
        }
    }
}
