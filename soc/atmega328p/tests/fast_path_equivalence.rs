use essiun_atmega328p::system::Atmega328pSystem;
use essiun_atmega328p::{
    adc::AvrAdc,
    analog_comparator::AvrAnalogComparator,
    eeprom::AvrEeprom,
    spi::AvrSpi,
    timer::{Timer8, Timer16, TimerBase},
    twi::{AvrTwi, EmptyBus},
    usart::AvrUsart,
    watchdog::AvrWatchdog,
};
use proptest::prelude::*;

const DIR: &str = env!("CARGO_MANIFEST_DIR");

fn compare(mut reference: Atmega328pSystem, mut fast: Atmega328pSystem, steps: usize) {
    for i in 0..steps {
        assert_eq!(reference.step_one_reference(), fast.step_one(), "step {i}");
        if i % 1000 == 0 || i + 1 == steps || reference.is_halted() {
            assert_eq!(
                reference.debug_state_fingerprint(),
                fast.debug_state_fingerprint(),
                "step {i}"
            );
        }
        assert_eq!(
            reference.usart0.drain_tx(),
            fast.usart0.drain_tx(),
            "UART step {i}"
        );
        if reference.is_halted() {
            break;
        }
    }
}

#[test]
fn assembled_firmware_reference_equivalence() {
    for name in [
        "blink",
        "uart_hello",
        "timer0_irq",
        "timer1_irq",
        "timer2_irq",
        "uart_echo",
        "pointer_chain",
        "call_chain",
        "multibyte_arith",
        "lpm_table",
        "push_pop",
        "lds_sts",
        "bit_ops",
        "pair_arith",
        "reti_restore",
        "mul_chain",
        "muls_chain",
        "mulsu_chain",
        "adc_uart",
        "int0_eeprom_counter",
        "wdt_recovery",
    ] {
        let Some(elf) = essiun_testkit::firmware::build_avr_asm(DIR, name) else {
            continue;
        };
        let mut a = Atmega328pSystem::new();
        let mut b = Atmega328pSystem::new();
        a.load_elf(&elf).unwrap();
        b.load_elf(&elf).unwrap();
        if name == "uart_echo" {
            for byte in b"abc" {
                a.push_uart_rx(*byte);
                b.push_uart_rx(*byte);
            }
        }
        compare(a, b, 10_000);
    }
}

#[test]
fn platformio_reference_equivalence() {
    for name in [
        "blink",
        "analog_serial",
        "wire_sensor",
        "eeprom_int",
        "wdt_safety",
        "compute_bench",
    ] {
        let Some(hex) = essiun_testkit::firmware::build_pio_hex(DIR, name) else {
            continue;
        };
        let image = essiun_core::hex::parse(std::str::from_utf8(&hex).unwrap()).unwrap();
        let mut a = Atmega328pSystem::new();
        let mut b = Atmega328pSystem::new();
        for block in &image.blocks {
            a.load_flash(block.address as usize, &block.bytes);
            b.load_flash(block.address as usize, &block.bytes);
        }
        if name == "analog_serial" {
            a.adc.set_channel_voltage_mv(0, 2500, 5000);
            b.adc.set_channel_voltage_mv(0, 2500, 5000);
        }
        compare(a, b, 10_000);
    }
}

#[test]
fn interrupt_eeprom_and_watchdog_traces() {
    use essiun_atmega328p::twi::MemSlave;
    for name in ["int0_eeprom_counter", "wdt_recovery", "twi_sensor"] {
        let Some(elf) = essiun_testkit::firmware::build_avr_asm(DIR, name) else {
            continue;
        };
        let mut a = Atmega328pSystem::new();
        let mut b = Atmega328pSystem::new();
        a.load_elf(&elf).unwrap();
        b.load_elf(&elf).unwrap();
        if name == "int0_eeprom_counter" {
            a.eeprom.set_write_cycles(20);
            b.eeprom.set_write_cycles(20);
            a.eeprom.set_cell(0, 5);
            b.eeprom.set_cell(0, 5);
            a.gpio.portd.pin_input = 1 << 2;
            b.gpio.portd.pin_input = 1 << 2;
        }
        if name == "wdt_recovery" {
            for i in 0..16 {
                a.wdt.set_timeout_cycles(i, 200);
                b.wdt.set_timeout_cycles(i, 200);
            }
        }
        if name == "twi_sensor" {
            a.twi.set_action_cycles(2);
            b.twi.set_action_cycles(2);
            a.set_twi_bus(Box::new(MemSlave::new(0x68, vec![0xab, 0xcd])));
            b.set_twi_bus(Box::new(MemSlave::new(0x68, vec![0xab, 0xcd])));
        }
        for step in 0..10_000 {
            if name == "int0_eeprom_counter" && step == 1000 {
                a.gpio.portd.pin_input = 0;
                b.gpio.portd.pin_input = 0;
            }
            assert_eq!(a.step_one_reference(), b.step_one(), "{name} step {step}");
            if step % 100 == 0 {
                assert_eq!(
                    a.debug_state_fingerprint(),
                    b.debug_state_fingerprint(),
                    "{name} step {step}"
                );
            }
            assert_eq!(a.usart0.drain_tx(), b.usart0.drain_tx());
            if a.is_halted() {
                break;
            }
        }
        assert_eq!(
            a.debug_state_fingerprint(),
            b.debug_state_fingerprint(),
            "{name} final"
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn random_flash_reference_equivalence(words in prop::collection::vec(any::<u16>(), 1..128), regs in prop::collection::vec(any::<u8>(), 32..33), sp in prop_oneof![0u16..0x110, 0x8f0u16..0x910, any::<u16>()]) {
        let mut a = Atmega328pSystem::new();
        let mut b = Atmega328pSystem::new();
        for (i, word) in words.iter().enumerate() {
            a.flash[i*2..i*2+2].copy_from_slice(&word.to_le_bytes());
            b.flash[i*2..i*2+2].copy_from_slice(&word.to_le_bytes());
        }
        a.cpu.r.copy_from_slice(&regs);
        b.cpu.r.copy_from_slice(&regs);
        a.cpu.sp = sp;
        b.cpu.sp = sp;
        for _ in 0..32 {
            prop_assert_eq!(a.step_one_reference(), b.step_one());
            prop_assert_eq!(a.debug_state_fingerprint(), b.debug_state_fingerprint());
            if a.is_halted() { break; }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]
    #[test]
    fn peripheral_advance_matches_ticks(config in any::<u8>(), count in any::<u16>(), ocr in any::<u16>(), n in 0u64..5000) {
        let mut t0 = Timer8::new();
        t0.io_write(TimerBase::Timer0, 0x44, config);
        t0.io_write(TimerBase::Timer0, 0x45, config >> 3);
        t0.io_write(TimerBase::Timer0, 0x46, count as u8);
        t0.io_write(TimerBase::Timer0, 0x47, ocr as u8);
        t0.io_write(TimerBase::Timer0, 0x48, (ocr >> 8) as u8);
        t0.io_write(TimerBase::Timer0, 0x6e, config);
        for _ in 0..(count & 0x03ff) { t0.tick(); }
        t0.io_write(TimerBase::Timer0, 0x45, config); // may change divisor mid-prescale
        let mut slow = t0.clone();
        let got = t0.advance(n);
        let mut expected = false;
        for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected);
        prop_assert_eq!(format!("{t0:?}"), format!("{slow:?}"));

        let mut t2 = Timer8::new_timer2();
        t2.io_write(TimerBase::Timer2, 0xb0, config);
        t2.io_write(TimerBase::Timer2, 0xb1, config >> 3);
        t2.io_write(TimerBase::Timer2, 0xb2, count as u8);
        t2.io_write(TimerBase::Timer2, 0xb3, ocr as u8);
        t2.io_write(TimerBase::Timer2, 0xb4, (ocr >> 8) as u8);
        for _ in 0..(count & 0x03ff) { t2.tick(); }
        t2.io_write(TimerBase::Timer2, 0xb1, config);
        let mut slow = t2.clone(); let got = t2.advance(n);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected);
        prop_assert_eq!(format!("{t2:?}"), format!("{slow:?}"));

        let mut t1 = Timer16::new();
        t1.tccra = config; t1.tccrb = config >> 3; t1.tcnt = count; t1.ocra = ocr; t1.ocrb = ocr.rotate_left(8); t1.timsk = config;
        for _ in 0..(count & 0x03ff) { t1.tick(); }
        t1.tccrb = config;
        let mut slow = t1.clone(); let got = t1.advance(n);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected);
        prop_assert_eq!(format!("{t1:?}"), format!("{slow:?}"));

        let mut adc = AvrAdc::new();
        adc.io_write(0x7c, config);
        adc.io_write(0x7a, 0xc0 | (config & 0x47)); // ADEN + ADSC, varied prescaler/trigger
        let mut slow = adc.clone(); let got = adc.advance(n);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected); prop_assert_eq!(format!("{adc:?}"), format!("{slow:?}"));

        let mut spi = AvrSpi::new(); spi.io_write(0x4c, 0x50 | (config & 0x03)); spi.io_write(0x4e, count as u8);
        let mut slow = spi.clone(); let got = spi.advance(n);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected); prop_assert_eq!(format!("{spi:?}"), format!("{slow:?}"));

        let mut twi = AvrTwi::new(); twi.io_write(0xbc, 0xa4 | (config & 0x01)); // TWINT + TWSTA + TWEN
        let mut slow = twi.clone(); let got = twi.advance(n, &mut EmptyBus);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(&mut EmptyBus); }
        prop_assert_eq!(got, expected); prop_assert_eq!(format!("{twi:?}"), format!("{slow:?}"));

        let mut ee = AvrEeprom::new();
        ee.io_write(0x40, config);
        ee.io_write(0x41, count as u8);
        ee.io_write(0x3f, 0x04); // EEMPE window
        if config & 1 != 0 { ee.io_write(0x3f, 0x02); } // active write
        let mut slow = ee.clone(); let got = ee.advance(n);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected); prop_assert_eq!(format!("{ee:?}"), format!("{slow:?}"));

        let mut uart = AvrUsart::new();
        uart.io_write(0xc1, 0x10); // RXEN0
        uart.io_write(0xc4, config);
        uart.inject_rx_after_frame(count as u8);
        let mut slow = uart.clone(); let got = uart.advance(n);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected); prop_assert_eq!(format!("{uart:?}"), format!("{slow:?}"));

        let mut wdt = AvrWatchdog::new(); wdt.io_write(0x60, 0x18); wdt.io_write(0x60, config);
        let mut slow = wdt.clone(); let got = wdt.advance(n);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(); }
        prop_assert_eq!(got, expected); prop_assert_eq!(format!("{wdt:?}"), format!("{slow:?}"));

        let mut ac = AvrAnalogComparator::new(); ac.io_write(0x50, config);
        ac.set_ain0_mv(count as u32); ac.set_ain1_mv(ocr as u32);
        let mut slow = ac.clone(); let got = ac.advance(n, false, false, None);
        let mut expected = false; for _ in 0..n { expected |= slow.tick(false, false, None); }
        prop_assert_eq!(got, expected); prop_assert_eq!(format!("{ac:?}"), format!("{slow:?}"));
    }
}
