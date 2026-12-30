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
        for source in 0..9 {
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
                _ => {
                    s.push_uart_rx(42);
                    s.usart0.io_write(0xc1, 0x90);
                    mode == 0
                }
            };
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
