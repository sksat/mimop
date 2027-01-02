//! Delays between the pins and what software sees (DS40002061B, sections 13.1, 14.2.4 and 16.6).
use mimop::time::Tick;
use mimop_atmega328p::system::Atmega328pSystem as System;

const PINB_PORTB_SBI: u16 = 0x9a2b; // SBI PORTB, 3
const IN_R17_PINB: u16 = 0xb113;
const LDS_R17_PINB: [u16; 2] = [0x9110, 0x0023];
const NOP: u16 = 0;

fn system(code: &[u16]) -> System {
    let mut s = System::new();
    let code: Vec<u8> = code.iter().flat_map(|word| word.to_le_bytes()).collect();
    s.load_flash(0, &[0; 256]);
    s.load_flash(0, &code);
    s.gpio.portb.set_ddr(8);
    s
}

/// Run through both paths and return R17.
fn read_back(code: &[u16], steps: usize) -> u8 {
    let mut stepped = system(code);
    for _ in 0..steps {
        stepped.step_one_reference();
    }
    let mut batched = system(code);
    batched.run_until(stepped.current_tick);
    assert_eq!(
        stepped.debug_state_fingerprint(),
        batched.debug_state_fingerprint()
    );
    stepped.cpu.r[17]
}

#[test]
fn reading_back_a_pin_needs_a_nop() {
    assert_eq!(read_back(&[PINB_PORTB_SBI, IN_R17_PINB], 2), 0);
    assert_eq!(read_back(&[PINB_PORTB_SBI, NOP, IN_R17_PINB], 3), 8);
    // LDS reads in its second clock.
    let [lds, address] = LDS_R17_PINB;
    assert_eq!(read_back(&[PINB_PORTB_SBI, lds, address], 2), 8);
    // So does the write of a direction or of PINx.
    assert_eq!(read_back(&[PINB_PORTB_SBI, NOP, 0x9a1b, IN_R17_PINB], 4), 8); // SBI PINB, 3
    assert_eq!(
        read_back(&[PINB_PORTB_SBI, NOP, 0x9a1b, NOP, IN_R17_PINB], 5),
        0
    );
}

#[test]
fn a_pin_change_sets_its_flag_after_three_clocks() {
    let mut s = system(&[]);
    s.extint.io_write(0x6b, 1); // PCMSK0
    s.run_until(Tick(10));
    s.gpio.portb.set_host_input(1, 1);
    // The clock that ends at 11 samples the change.
    s.run_until(Tick(13));
    assert_eq!(s.extint.io_read_raw(0x3b), Some(0));
    s.run_until(Tick(14));
    assert_eq!(s.extint.io_read_raw(0x3b), Some(1));
}

#[test]
fn a_capture_follows_its_edge_after_three_samples() {
    for (noise_canceler, icr) in [(0, 13), (0x80, 17)] {
        let mut s = system(&[]);
        s.timer1.tccrb = 0x41 | noise_canceler; // rising edge, no prescaler
        s.run_until(Tick(10));
        s.gpio.portb.set_host_input(1, 1);
        s.run_until(Tick(30));
        assert_eq!((s.timer1.icr, s.timer1.tifr & 0x20), (icr, 0x20));
    }
}

#[test]
fn a_pulse_of_two_samples_passes_the_edge_detector() {
    for (noise_canceler, flag) in [(0, 0x20), (0x80, 0)] {
        let mut s = system(&[]);
        s.timer1.tccrb = 0x41 | noise_canceler;
        s.gpio.portb.set_host_input(1, 1);
        s.run_until(Tick(2));
        s.gpio.portb.set_host_input(1, 0);
        s.run_until(Tick(30));
        assert_eq!(s.timer1.tifr & 0x20, flag);
    }
}

#[test]
fn the_program_counter_wraps_at_the_end_of_the_flash() {
    let mut s = system(&[0xcffe]); // RJMP .-2 words: from 0 to 0x3fff
    s.load_flash(0x7ffe, &NOP.to_le_bytes());
    s.step_one();
    assert_eq!(s.cpu.pc, 0x3fff);
    s.step_one(); // NOP in the last word
    s.step_one(); // RJMP at 0 again
    assert!(!s.is_halted());
    assert_eq!(s.cpu.pc, 0x3fff);
    // The return address of a call in the last word is 0.
    s.load_flash(0x7ffe, &0xd001u16.to_le_bytes()); // RCALL .+1
    s.step_one();
    assert_eq!((s.cpu.pc, s.cpu.sp), (1, 0x8fd));
    assert_eq!(s.bus.peek_u8(0x8ff), Some(0));
    assert_eq!(s.bus.peek_u8(0x8fe), Some(0));
}
