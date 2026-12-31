//! DS40002061B §§18.9–18.11 (ASSR and GTCCR), §10 (sleep).
use mimop::{state::SaveState, time::Tick};
use mimop_atmega328p::{system::Atmega328pSystem as System, timer::TimerBase::Timer2};

fn running() -> System {
    let mut s = System::new();
    s.load_flash(0, &0xcfffu16.to_le_bytes());
    s.timer2.connect_crystal();
    s.timer2.io_write(Timer2, 0xb6, 0x20);
    s
}
#[test]
fn independent_transfers_and_psrasy() {
    let mut s = running();
    let t = &mut s.timer2;
    for (addr, v) in [(0xb0, 0), (0xb1, 2), (0xb2, 77), (0xb3, 31), (0xb4, 32)] {
        t.io_write(Timer2, addr, v);
    }
    assert_eq!(t.io_read(Timer2, 0xb6), Some(0x3f));
    assert_eq!(t.io_read(Timer2, 0xb3), Some(31));
    t.advance(976);
    assert_eq!(t.tcnt, 0);
    t.io_write(Timer2, 0xb2, 88);
    t.tick();
    assert_eq!(t.io_read(Timer2, 0xb6), Some(32));
    assert_eq!(t.tcnt, 77);
    t.advance(2000);
    t.io_write(Timer2, 0x43, 2);
    assert_eq!(t.io_read(Timer2, 0x43), Some(2));
    t.advance(2000);
    assert_eq!(t.io_read(Timer2, 0x43), Some(0));
    assert_eq!(t.tcnt, 77);
    t.advance(2500);
    assert_eq!(t.tcnt, 78);
}
#[test]
fn external_clock_and_synchronization() {
    let mut s = System::new();
    let t = &mut s.timer2;
    t.connect_external_clock(1_000_000).unwrap();
    t.io_write(Timer2, 0xb6, 0x40);
    t.io_write(Timer2, 0xb6, 0x60);
    t.io_write(Timer2, 0xb1, 1);
    t.io_write(Timer2, 0xb2, 255);
    t.advance(66);
    assert_eq!(t.tifr & 1, 0);
    t.tick();
    assert_eq!(t.tifr & 1, 1);
}
proptest::proptest! {
 #![proptest_config(proptest::test_runner::Config::with_cases(32))]
 #[test]
 fn restore_pending(split in 4u64..55,end in 980u64..7000,cs in 1u8..8){
 let mut s=running();
 s.timer2.io_write(Timer2,0xb1,cs);
 s.timer1.tccrb=1;
 s.timer1.ocrb=2;
 s.adc.io_write(0x7b,5);
 s.adc.io_write(0x7a,0xa2);
 while s.current_tick.0<split {s.step_one();}
 assert!(s.adc.is_converting());
 let mut bulk=System::new();
 bulk.restore_state(&s.save_state().unwrap()).unwrap();
 bulk.run_until(Tick(end));
 while s.current_tick.0<end {s.step_one();}
 assert_eq!(s.save_state().unwrap(),bulk.save_state().unwrap());
 }
}
#[test]
fn power_save_firmware() {
    let Some(elf) =
        mimop_testkit::firmware::build_avr_asm(env!("CARGO_MANIFEST_DIR"), "async_second")
    else {
        return;
    };
    for smcr in [7, 15, 3] {
        let mut s = System::new();
        s.timer2.connect_crystal();
        s.load_elf(&elf).unwrap();
        s.cpu.r[18] = smcr;
        for second in 1..=3 {
            s.run_until(Tick(second * 16_000_000 - 100));
            assert_eq!(s.cpu.r[20], second as u8 - 1);
            s.run_until(Tick(second * 16_000_000 + 100_000));
            assert_eq!(s.cpu.r[20], second as u8);
        }
    }
}
