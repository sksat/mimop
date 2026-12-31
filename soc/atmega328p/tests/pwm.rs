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
    s.gpio.portb.ddr = 2;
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
