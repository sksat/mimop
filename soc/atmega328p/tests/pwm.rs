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
    s.gpio.portd.set_ddr(64);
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
    s.gpio.portd.set_ddr(32);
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
 s.gpio.portb.set_ddr(14);s.gpio.portd.set_ddr(104);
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

use mimop::{board::Board as _, board_io::BoardSignals};
use mimop_atmega328p::board::{Board, Wiring};
struct Uno;
impl Wiring for Uno {
    const ID: &'static str = "arduino-uno";
    const LED_PIN: u8 = 5;
}

#[test]
fn sub_instruction_vcd() {
    use mimop::record::{
        session::{Session, SessionOptions},
        signal::SignalKind,
    };
    let mut b = Board::<Uno>::new();
    let s = b.soc_mut();
    s.load_flash(0, &0xcfffu16.to_le_bytes());
    s.gpio.portb.set_ddr(2);
    s.timer1.tccra = 64;
    s.timer1.tccrb = 9;
    let mut bytes = Vec::new();
    {
        let mut session = Session::new(SessionOptions::default());
        session
            .start_recording(&mut b, &mut bytes, vec![SignalKind::Pad(1)])
            .unwrap();
        session.step(&mut b).unwrap();
        session.finish(&mut b).unwrap();
    }
    let trace = String::from_utf8(bytes).unwrap();
    assert!(
        trace.contains("#625\n1") && trace.contains("#1250\n0"),
        "{trace}"
    );
}

#[test]
fn firmware_edges() {
    for (name, pins, period, width, tolerance) in [
        ("pwm", &[18, 20, 21, 1, 2, 3][..], 32640u64, 8192u64, 0u64),
        ("tone_probe", &[5][..], 16000, 8000, 160),
        ("servo_probe", &[5][..], 320000, 24000, 40),
    ] {
        let mut b = Board::<Uno>::new();
        if name == "servo_probe" {
            let Some(elf) =
                mimop_testkit::firmware::build_avr_asm(env!("CARGO_MANIFEST_DIR"), name)
            else {
                continue;
            };
            b.soc_mut().load_elf(&elf).unwrap();
        } else {
            let Some(hex) =
                mimop_testkit::firmware::build_pio_hex(env!("CARGO_MANIFEST_DIR"), name)
            else {
                continue;
            };
            for block in mimop::hex::parse(std::str::from_utf8(&hex).unwrap())
                .unwrap()
                .blocks
            {
                b.soc_mut().load_flash(block.address as usize, &block.bytes);
            }
        }
        let mut edges = [const { Vec::new() }; 23];
        let mut last = 0;
        while b.current_tick().0 < period * 4 + 20000 {
            assert!(b.step_one(), "{name} {:?}", b.halt_reason());
            for &(t, p, _) in b.gpio_step_edges().iter().chain(std::iter::once(&(
                b.current_tick().0,
                b.gpio_pad_levels().unwrap(),
                0,
            ))) {
                for &pin in pins {
                    if (last ^ p) & (1 << pin) != 0 {
                        edges[pin].push((t, p & (1 << pin) != 0));
                    }
                }
                last = p;
            }
        }
        for &pin in pins {
            let (period, width) = if matches!(pin, 20 | 21) {
                (16384, 4160)
            } else {
                (period, width)
            };
            let samples = edges[pin]
                .windows(3)
                .filter(|e| e[0].1)
                .skip(1)
                .collect::<Vec<_>>();
            assert!(!samples.is_empty(), "{name} {pin} {:?}", edges[pin]);
            for e in samples {
                assert!(
                    (e[2].0 - e[0].0).abs_diff(period) <= tolerance
                        && (e[1].0 - e[0].0).abs_diff(width) <= tolerance,
                    "{name} {pin} {:?}",
                    edges[pin]
                );
            }
        }
    }
}

// §§15.7, 16.9 and 18.7. OCR writes remain readable while the comparator
// finishes the active slope. The extreme phase duties have no pulses.
#[test]
fn update_points_and_extremes() {
    let mut s = system();
    s.timer0.tccra = 0xb3;
    s.timer0.tccrb = 1;
    s.timer0.ocra = 0;
    s.timer0.ocrb = 255;
    s.gpio.portd.set_ddr(96);
    s.run_until(Tick(256));
    assert_eq!(s.gpio.portd.read_pin(), 64);
    s.step_one();
    assert_eq!(s.gpio.portd.read_pin(), 0);
    s.timer0.io_write(Timer0, 0x47, 8);
    assert_eq!(s.timer0.io_read(Timer0, 0x47), Some(8));
    s.timer0.tifr = 0;
    s.run_until(Tick(511));
    assert_eq!(s.timer0.tifr & 2, 0);
    s.run_until(Tick(520));
    assert_eq!(s.gpio.portd.read_pin(), 64);
    s.step_one();
    assert_eq!(s.gpio.portd.read_pin(), 0);

    let mut s = system();
    s.gpio.portb.set_ddr(6);
    s.timer1.tccra = 0xa1;
    s.timer1.tccrb = 1;
    s.timer1.ocrb = 255;
    s.run_until(Tick(510));
    for _ in 0..510 {
        s.step_one();
        assert_eq!(s.gpio.portb.read_pin(), 4);
    }
    s.timer1.io_write(0x89, 255);
    s.timer1.io_write(0x88, 12);
    assert_eq!(s.timer1.ocra, 12);
    s.run_until(Tick(1276));
    assert_eq!(s.gpio.portb.read_pin(), 4);
    s.run_until(Tick(1519));
    assert_eq!(s.gpio.portb.read_pin(), 6);
}

// §17. TSM releases both synchronous dividers on the same cycle.
#[test]
fn shared_prescaler_and_external_falling() {
    let mut s = system();
    s.cpu.r[16] = 129;
    s.load_flash(0, &0xbd03u16.to_le_bytes());
    s.load_flash(20, &0xbd13u16.to_le_bytes());
    s.timer0.tccrb = 2;
    s.timer1.tccrb = 2;
    s.run_until(Tick(10));
    assert_eq!(s.timer2.io_read(Timer2, 0x43), Some(129));
    s.run_until(Tick(18));
    assert_eq!((s.timer0.tcnt, s.timer1.tcnt), (0, 0));
    s.step_one();
    assert_eq!((s.timer0.tcnt, s.timer1.tcnt), (1, 1));
    s.timer0.tccrb = 6;
    s.timer1.tccrb = 6;
    s.gpio.portd.set_pin_input(48);
    s.run_until(Tick(24));
    s.gpio.portd.set_pin_input(0);
    s.run_until(Tick(26));
    assert_eq!((s.timer0.tcnt, s.timer1.tcnt), (1, 1));
    s.step_one();
    assert_eq!((s.timer0.tcnt, s.timer1.tcnt), (2, 2));
}

// §18.9. The pin belongs to the timer domain, independently of flag delivery.
#[test]
fn asynchronous_oc_and_pin_interrupt() {
    let mut s = system();
    s.gpio.portb.set_ddr(8);
    s.extint.io_write(0x6b, 8);
    s.timer2.connect_external_clock(1_000_000).unwrap();
    for (a, v) in [(0xb6, 64), (0xb6, 96), (0xb0, 0x42), (0xb1, 1), (0xb3, 3)] {
        s.timer2.io_write(Timer2, a, v);
    }
    s.run_until(Tick(95));
    assert_eq!(s.gpio.portb.read_pin(), 0);
    s.step_one();
    assert_eq!(s.gpio.portb.read_pin(), 8);
    s.run_until(Tick(99));
    assert_ne!(s.extint.io_read_raw(0x3b).unwrap() & 1, 0);
    assert_eq!(s.timer2.tifr & 2, 0);
    s.run_until(Tick(115));
    assert_eq!(s.timer2.tifr & 2, 2);
    s.run_until(Tick(160));
    assert_eq!(s.gpio.portb.read_pin(), 0);
}

// §§15.9 and 18.11, COMnA toggle requires WGMn2 in PWM. COMnB=01
// leaves the PORT latch in control.
#[test]
fn variable_top_toggle_and_reserved_b() {
    for mode in [5, 7] {
        let mut s = system();
        s.gpio.portd.set_ddr(96);
        s.gpio.portd.set_port(32);
        s.timer0.io_write(Timer0, 0x47, 7);
        s.timer0.io_write(Timer0, 0x48, 3);
        s.timer0.io_write(Timer0, 0x44, 0x50 | mode & 3);
        s.timer0.io_write(Timer0, 0x45, 9);
        let period = if mode == 5 { 14 } else { 8 };
        for tick in 1..=60 {
            s.step_one();
            let high = tick >= 8 && ((tick - 8) / period) & 1 == 0;
            assert_eq!(
                s.gpio.portd.read_pin(),
                32 | (u8::from(high) * 64),
                "{mode} at {tick}"
            );
        }
    }
}

// §16.9. ICR1 is live, OCR1A in mode 15 is buffered until BOTTOM.
#[test]
fn lowering_top() {
    let mut t = mimop_atmega328p::timer::Timer16::new();
    t.ocra = 15;
    t.icr = 15;
    t.tccra = 3;
    t.tccrb = 25;
    t.advance(8);
    t.io_write(0x88, 4);
    t.advance(7);
    assert_eq!((t.tcnt, t.tifr & 3), (15, 0));
    t.tick();
    assert_eq!((t.tcnt, t.tifr & 3), (0, 3));
    t.advance(5);
    assert_eq!(t.tcnt, 0);
    t.io_write(0x80, 2);
    t.advance(8);
    t.io_write(0x86, 4);
    t.advance(8);
    assert_eq!(t.tcnt, 16);
    t.advance(65520);
    assert_eq!(t.tcnt, 0);
}

// §17.2. Enabling the edge detector on a stable high T0 is not a rise.
#[test]
fn stable_high_clock_select() {
    let mut s = system();
    s.gpio.portd.set_pin_input(16);
    s.cpu.r[16] = 7;
    s.load_flash(0, &0xbd05u16.to_le_bytes());
    s.run_until(Tick(10));
    assert_eq!(s.timer0.tcnt, 0);
    s.gpio.portd.set_pin_input(0);
    s.run_until(Tick(15));
    s.gpio.portd.set_pin_input(16);
    s.run_until(Tick(18));
    assert_eq!(s.timer0.tcnt, 1);
}
