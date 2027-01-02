//! DS40002061B §§24.3–24.4, §24.9.4 and tables 24-1, 24-6.
use mimop::time::Tick;
use mimop_atmega328p::system::Atmega328pSystem as System;

fn armed(source: u8) -> System {
    let mut s = System::new();
    s.load_flash(0, &[0; 512]);
    s.adc.io_write(0x7b, source);
    s.adc.io_write(0x7a, 0xa2);
    s
}
#[test]
fn masked_flags_trigger_once() {
    for i in 1..=7 {
        let mut s = armed(i);
        match i {
            1 => s.ac.set_ain0_mv(2000),
            2 => {
                s.extint.io_write(0x69, 3);
                s.extint.prime_pins(0, 0, 0);
                s.gpio.portd.set_pin_input(4);
            }
            3 => {
                s.timer0.ocra = 0;
                s.timer0.tccrb = 1;
            }
            4 => {
                s.timer0.tcnt = 255;
                s.timer0.tccrb = 1;
            }
            5 => {
                s.timer1.ocrb = 0;
                s.timer1.tccrb = 1;
            }
            6 => {
                s.timer1.tcnt = 65535;
                s.timer1.tccrb = 1;
            }
            _ => {
                s.timer1.tccrb = 0x40;
                s.gpio.portb.set_pin_input(1);
            }
        }
        // The edge detector of the capture unit takes three samples.
        let delay = if i == 7 { 2 } else { 0 };
        s.run_until(Tick(delay));
        assert!(!s.adc.is_converting(), "ADTS {i}");
        s.step_one();
        assert!(s.adc.is_converting(), "ADTS {i}");
        s.run_until(Tick(59));
        s.adc.set_channel_raw(0, 123);
        s.run_until(Tick(60 + delay));
        s.adc.set_channel_raw(0, 456);
        s.run_until(Tick(105));
        assert!(s.adc.is_converting(), "ADTS {i}");
        s.run_until(Tick(106 + delay));
        assert_eq!(s.adc.observable_result(), 123);
        s.adc.clear_irq();
        s.run_until(Tick(230));
        assert_eq!(s.adc.io_read_raw(0x7a), Some(0xa2));
    }
}
#[test]
fn switching_and_busy_edges() {
    let mut s = armed(4);
    s.timer1.tifr = 4;
    s.step_one();
    s.adc.io_write(0x7b, 5);
    s.step_one();
    assert!(s.adc.is_converting());
    s.timer1.tifr = 0;
    s.step_one();
    s.timer1.tifr = 4;
    s.run_until(Tick(107));
    assert!(!s.adc.is_converting());
    s.run_until(Tick(230));
    assert!(!s.adc.is_converting());
    s.adc.io_write(0x7b, 0);
    s.step_one();
    assert!(!s.adc.is_converting());
}
#[test]
fn timer1_b_firmware() {
    let Some(elf) =
        mimop_testkit::firmware::build_avr_asm(env!("CARGO_MANIFEST_DIR"), "adc_timer1")
    else {
        return;
    };
    let mut s = System::new();
    s.load_elf(&elf).unwrap();
    s.adc.set_channel_raw(0, 731);
    s.run_until(Tick(2000));
    assert_eq!(s.cpu.reg_pair(20), 731);
    assert!(s.cpu.reg_pair(22) >= 6);
}

// DS40002061B §16.6.2 and §23.3.2, ACIC and ICNC1.
#[test]
fn capture_filters_short_comparator_pulses() {
    let mut s = armed(7);
    s.timer1.tccrb = 0xc1;
    s.ac.io_write(0x50, 4);
    s.ac.set_ain0_mv(1);
    s.run_until(Tick(3));
    s.ac.set_ain0_mv(0);
    s.step_one();
    s.ac.set_ain0_mv(1);
    // Four equal samples of the noise canceler, then three of the edge detector.
    s.run_until(Tick(10));
    assert!(!s.adc.is_converting());
    s.step_one();
    assert_eq!(s.timer1.icr, 11);
    assert!(s.adc.is_converting());
}
