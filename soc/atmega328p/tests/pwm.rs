//! DS40002061B §§15–18, Modes of Operation, Compare Match Output Unit,
//! External Clock Source and GTCCR.
use mimop::{state::SaveState, time::Tick};
use mimop_atmega328p::{system::Atmega328pSystem as System, timer::TimerBase::*};

fn system() -> System {
    let mut s = System::new();
    s.load_flash(0, &[0; 8192]);
    s
}

#[test]
fn force_ddr_and_compare_inhibit() {
    let mut s = system();
    s.timer0.io_write(Timer0, 0x44, 0x40);
    s.timer0.io_write(Timer0, 0x45, 128);
    s.step_one();
    assert_eq!(s.gpio.portd.read_pin(), 0);
    s.gpio.portd.ddr = 64;
    assert_eq!(s.gpio.portd.read_pin(), 64);
    assert_eq!((s.timer0.tifr, s.timer0.tccrb), (0, 0));
    s.timer0.io_write(Timer0, 0x46, 0);
    s.timer0.io_write(Timer0, 0x45, 1);
    s.step_one();
    assert_eq!(s.timer0.tifr, 0);
    s.run_until(Tick(258));
    assert_eq!(s.gpio.portd.read_pin(), 0);
    assert_eq!(s.timer0.tifr, 7);
}

#[test]
fn timer1_top_and_period() {
    for mode in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 15] {
        let mut s = system();
        let t = &mut s.timer1;
        t.icr = 11;
        t.ocra = 11;
        t.ocrb = 3;
        t.io_write(0x80, 0x20 | mode & 3);
        t.io_write(0x81, ((mode & 12) << 1) | 1);
        let top = match mode {
            1 | 5 => 255,
            2 | 6 => 511,
            3 | 7 => 1023,
            _ => 11,
        };
        let dual = matches!(mode,1..=3|8..=11);
        t.advance(top);
        assert_eq!(u64::from(t.tcnt), top);
        t.advance(if dual { top } else { 1 });
        assert_eq!(t.tcnt, 0, "mode {mode}");
        assert_eq!(t.tifr & 1, u8::from(!matches!(mode, 4 | 12)));
        assert_eq!(t.tifr & 32 != 0, matches!(mode, 8 | 10 | 12 | 14));
    }
}

#[test]
fn t1_counts_oc0b_with_three_samples() {
    let mut s = system();
    s.gpio.portd.ddr = 32;
    s.timer0.tccra = 0x12;
    s.timer0.ocra = 4;
    s.timer0.ocrb = 2;
    s.timer0.tccrb = 1;
    s.timer1.tccrb = 7;
    s.run_until(Tick(5));
    assert_eq!(s.timer1.tcnt, 0);
    s.step_one();
    assert_eq!(s.timer1.tcnt, 1);
    s.run_until(Tick(36));
    assert_eq!(s.timer1.tcnt, 4);
}

proptest::proptest! {
 #![proptest_config(proptest::test_runner::Config::with_cases(64))]
 #[test]
 fn resume_pwm(mode in 0u8..16,split in 1u64..600, end in 601u64..3000, compare in 0u16..80){
 let mut s=system();
 s.gpio.portb.ddr=14;s.gpio.portd.ddr=104;
 s.timer1.icr=53;s.timer1.ocra=59;s.timer1.ocrb=compare;
 s.timer1.io_write(0x80,0xb0|mode&3);
 s.timer1.io_write(0x81,((mode&12)<<1)|1);
 s.timer0.tccra=0xa3;s.timer0.tccrb=1;s.timer0.ocrb=compare as u8;
 s.timer2.tccra=0xa1;s.timer2.tccrb=1;s.timer2.ocra=compare as u8;
 while s.current_tick.0<split{s.step_one();}
 s.timer1.io_write(0x8a,17);
 let mut bulk=system();
 bulk.restore_state(&s.save_state().unwrap()).unwrap();
 bulk.run_until(Tick(end));
 while s.current_tick.0<end{s.step_one();}
 assert_eq!(s.debug_state_fingerprint(),bulk.debug_state_fingerprint());
 }
}
