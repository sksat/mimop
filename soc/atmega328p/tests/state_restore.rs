use mimop::state::{SaveState, StateError};
use mimop::time::Tick;
use mimop_atmega328p::system::Atmega328pSystem;
use mimop_atmega328p::timer::TimerBase;

fn advance(system: &mut Atmega328pSystem, target: u64, stepped: bool) {
    if stepped {
        while system.current_tick.0 < target && !system.is_halted() {
            system.step_one();
        }
    } else {
        system.run_until(Tick(target));
    }
}

fn loop_program() -> Atmega328pSystem {
    let mut system = Atmega328pSystem::new();
    // LDI R16, 0xff; OUT DDRB, R16; RJMP -1.
    for (addr, word) in [(0, 0xef0f_u16), (2, 0xb904), (4, 0xcfff)] {
        system.load_flash(addr, &word.to_le_bytes());
    }
    system
}

#[test]
fn timer_prescalers_keep_their_identity_after_restore() {
    let mut reference = loop_program();
    reference.timer0.io_write(TimerBase::Timer0, 0x45, 3);
    reference.timer2.io_write(TimerBase::Timer2, 0xb1, 3);

    reference.run_until(Tick(256));
    assert_eq!(reference.timer0.tcnt, 4);
    assert_eq!(reference.timer2.tcnt, 8);

    reference.run_until(Tick(280));
    let saved = reference.save_state().unwrap();
    let mut restored = Atmega328pSystem::new();
    restored.restore_state(&saved).unwrap();
    assert_eq!(restored.save_state().unwrap(), saved);

    let end = reference.current_tick.0 + 4096;
    reference.run_until(Tick(end));
    restored.run_until(Tick(end));
    assert_eq!(restored.timer0.tcnt, reference.timer0.tcnt);
    assert_eq!(restored.timer2.tcnt, reference.timer2.tcnt);
    assert_eq!(
        restored.save_state().unwrap(),
        reference.save_state().unwrap()
    );
}

#[test]
fn continuation_and_fork() {
    for split in [0, 1, 7, 39, 101] {
        let mut reference = loop_program();
        let mut candidate = loop_program();
        reference.run_until(Tick(split));
        while candidate.current_tick.0 < split && !candidate.is_halted() {
            candidate.step_one();
        }
        let saved = candidate.save_state().unwrap();
        if split == 0 {
            println!("ATmega328P saved bytes: {}", saved.len());
        }
        let mut restored = Atmega328pSystem::new();
        restored.restore_state(&saved).unwrap();
        assert_eq!(restored.save_state().unwrap(), saved);
        advance(&mut reference, 200, split % 2 == 0);
        advance(&mut restored, 200, split % 2 != 0);
        assert_eq!(reference.current_tick, restored.current_tick);
        assert_eq!(reference.is_halted(), restored.is_halted());
        assert_eq!(reference.gpio.portb.port(), restored.gpio.portb.port());
        assert_eq!(reference.usart0.drain_tx(), restored.usart0.drain_tx());
        let a = reference.save_state().unwrap();
        let b = restored.save_state().unwrap();
        assert_eq!(
            a.iter().zip(&b).position(|(x, y)| x != y),
            None,
            "split {split}; lengths {} {}",
            a.len(),
            b.len()
        );
    }
    let mut original = loop_program();
    original.run_until(Tick(30));
    let mut fork = original.fork().unwrap();
    assert_eq!(original.save_state().unwrap(), fork.save_state().unwrap());
    fork.step_one();
    assert_ne!(original.save_state().unwrap(), fork.save_state().unwrap());
}

#[test]
fn failed_restore_is_atomic() {
    let mut target = loop_program();
    target.step_one();
    let before = target.save_state().unwrap();
    let mut corrupt = before.clone();
    corrupt[20] ^= 1;
    assert!(target.restore_state(&corrupt).is_err());
    assert_eq!(target.save_state().unwrap(), before);
    let other = mimop::state::encode_state(
        mimop::state::StateMeta {
            id: "wrong",
            variant: &[],
            schema_version: 1,
            firmware_fingerprint: None,
        },
        &0u8,
    )
    .unwrap();
    assert!(matches!(
        target.restore_state(&other),
        Err(StateError::IdMismatch { .. })
    ));
    assert_eq!(target.save_state().unwrap(), before);
}

fn peripheral_program() -> Atmega328pSystem {
    let mut system = loop_program();
    system.usart0.io_write(0xc1, 0x18); // RX and TX enabled.
    system.usart0.io_write(0xc4, 0); // UBRR written, even though value is reset value.
    assert_eq!(
        system.usart0.inject_rx_after_frame(b'R'),
        mimop_atmega328p::usart::RxEnqueue::Accepted
    );
    system.usart0.io_write(0xc6, b'T');
    system.eeprom.set_write_cycles(80);
    system.eeprom.io_write(0x41, 7);
    system.eeprom.io_write(0x40, 0x5a);
    system.eeprom.io_write(0x3f, 0x04); // EEMPE
    system.eeprom.io_write(0x3f, 0x02); // EEPE
    system.eeprom.take_pending_cpu_stall_cycles();
    system.adc.set_channel_raw(0, 0x123);
    system.adc.io_write(0x7a, 0xc7); // ADEN + ADSC + prescaler 128
    system.wdt.set_timeout_cycles(0, 300);
    system.wdt.io_write(0x60, 0x18);
    system.wdt.io_write(0x60, 0x08);
    system
}

#[test]
fn peripheral_in_flight_state_continues() {
    for split in [0, 1, 3, 20, 60, 90] {
        let mut reference = peripheral_program();
        let mut candidate = peripheral_program();
        reference.run_until(Tick(split));
        candidate.run_until(Tick(split));
        let bytes = candidate.save_state().unwrap();
        let mut restored = Atmega328pSystem::new();
        restored.restore_state(&bytes).unwrap();
        assert_eq!(restored.save_state().unwrap(), bytes);
        advance(&mut reference, 150, split % 2 == 0);
        advance(&mut restored, 150, split % 2 != 0);
        assert_eq!(reference.usart0.drain_tx(), restored.usart0.drain_tx());
        assert_eq!(reference.gpio.portb.port(), restored.gpio.portb.port());
        assert_eq!(reference.current_tick, restored.current_tick);
        assert_eq!(
            reference.save_state().unwrap(),
            restored.save_state().unwrap()
        );
    }
}

#[test]
fn custom_twi_model_is_rejected_on_both_sides() {
    let bytes = loop_program().save_state().unwrap();
    let mut system = loop_program();
    system.set_twi_bus(Box::new(mimop_atmega328p::twi::EmptyBus));
    assert!(matches!(
        system.save_state(),
        Err(StateError::Unsupported(_))
    ));
    assert!(matches!(
        system.restore_state(&bytes),
        Err(StateError::Unsupported(_))
    ));
}

#[test]
fn built_avr_firmware_continues_when_available() {
    let Some(bytes) =
        mimop_testkit::firmware::build_avr_asm(env!("CARGO_MANIFEST_DIR"), "uart_echo")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("AVR toolchain unavailable");
        return;
    };
    let make = || {
        let mut system = Atmega328pSystem::new();
        system.load_elf(&bytes).unwrap();
        system
    };
    for split in [1, 17, 101] {
        let mut reference = make();
        let mut candidate = make();
        reference.run_until(Tick(split));
        candidate.run_until(Tick(split));
        let bytes = candidate.save_state().unwrap();
        let mut restored = Atmega328pSystem::new();
        restored.restore_state(&bytes).unwrap();
        advance(&mut reference, 300, split % 2 == 0);
        advance(&mut restored, 300, split % 2 != 0);
        assert_eq!(reference.usart0.drain_tx(), restored.usart0.drain_tx());
        assert_eq!(
            reference.save_state().unwrap(),
            restored.save_state().unwrap()
        );
    }
}

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config { cases: 16, ..Default::default() })]
    #[test]
    fn random_restore_points(points in proptest::collection::vec(0u64..100, 0..4)) {
        let mut reference = loop_program();
        let mut candidate = loop_program();
        for point in points {
            let end = point.max(candidate.current_tick.0);
            reference.run_until(Tick(end));
            candidate.run_until(Tick(end));
            let bytes = candidate.save_state().unwrap();
            let mut restored = Atmega328pSystem::new();
            restored.restore_state(&bytes).unwrap();
            candidate = restored;
        }
        advance(&mut reference, 150, false);
        advance(&mut candidate, 150, true);
        proptest::prop_assert_eq!(reference.save_state().unwrap(), candidate.save_state().unwrap());
    }
}

#[test]
fn pending_timer_irq_after_sei_restores_inhibit_latch() {
    let make = || {
        let mut system = Atmega328pSystem::new();
        for (addr, word) in [(0, 0x9478u16), (2, 0x0000), (4, 0xcfff), (0x40, 0xcfff)] {
            system.load_flash(addr, &word.to_le_bytes());
        }
        system.timer0.timsk = 1;
        system.timer0.tifr = 1;
        system
    };
    let mut reference = make();
    let mut candidate = make();
    reference.step_one();
    candidate.step_one();
    let saved = candidate.save_state().unwrap();
    let mut restored = Atmega328pSystem::new();
    restored.restore_state(&saved).unwrap();
    assert_eq!(restored.save_state().unwrap(), saved);
    advance(&mut reference, 30, true);
    advance(&mut restored, 30, false);
    assert_eq!(reference.current_tick, restored.current_tick);
    assert_eq!(reference.cpu, restored.cpu);
    assert_eq!(
        reference.save_state().unwrap(),
        restored.save_state().unwrap()
    );
}
