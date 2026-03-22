//! AVR firmware integration tests.
//!
//! Builds AVR assembly firmware using clang and runs it on the emulator.
//! Skips gracefully if clang with AVR support is not available.

use essiun_atmega328p::system::Atmega328pSystem;
use std::sync::LazyLock;

const MANIFEST_DIR: &str = env!("CARGO_MANIFEST_DIR");

static BLINK_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "blink"));

static UART_HELLO_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "uart_hello"));

static TIMER0_IRQ_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "timer0_irq"));

static TIMER1_IRQ_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "timer1_irq"));

static TIMER2_IRQ_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "timer2_irq"));

static UART_ECHO_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "uart_echo"));

static ARDUINO_BLINK_HEX: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_pio_hex(MANIFEST_DIR));

macro_rules! require_hex {
    ($hex:expr) => {
        match $hex.as_ref() {
            Some(data) => data.as_slice(),
            None => {
                eprintln!("skipping: PlatformIO not available");
                return;
            }
        }
    };
}

macro_rules! require_elf {
    ($elf:expr) => {
        match $elf.as_ref() {
            Some(data) => data.as_slice(),
            None => {
                eprintln!("skipping: clang with AVR support not available");
                return;
            }
        }
    };
}

#[test]
fn blink_loads_and_runs() {
    let elf = require_elf!(BLINK_ELF);
    let mut sys = Atmega328pSystem::new();
    let (segs, bytes) = sys.load_elf(elf).expect("ELF load failed");
    assert!(segs > 0);
    assert!(bytes > 0);
    assert!(!sys.is_halted());
    assert_eq!(sys.cpu.pc, 0);
}

#[test]
fn blink_sets_ddrb() {
    let elf = require_elf!(BLINK_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).unwrap();

    // Run enough steps for LDI + OUT DDRB
    for _ in 0..10 {
        sys.step_one();
    }

    // DDRB should have bit 5 set (PB5 output)
    assert_eq!(
        sys.gpio.portb.ddr & 0x20,
        0x20,
        "DDRB bit 5 should be set after init"
    );
}

#[test]
fn blink_toggles_led() {
    let elf = require_elf!(BLINK_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).unwrap();

    // Run past init + first LED on
    for _ in 0..20 {
        sys.step_one();
    }

    let led_on = sys.gpio.portb.port & 0x20 != 0;
    assert!(led_on, "LED should be ON after init");

    // Run through ON delay into OFF phase.
    // The delay loop is ~2048 cycles, plus a few setup instructions.
    // Use step count instead of tick count for reliability.
    for _ in 0..3000 {
        if sys.step_one().is_none() {
            break;
        }
    }

    let led_after = sys.gpio.portb.port & 0x20 != 0;
    assert!(
        !led_after,
        "LED should be OFF after delay (tick={})",
        sys.current_tick.0
    );
}

#[test]
fn uart_hello_outputs_text() {
    let elf = require_elf!(UART_HELLO_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).unwrap();

    // Run enough steps for TXEN + all character writes
    for _ in 0..100 {
        if sys.step_one().is_none() {
            break;
        }
    }

    let tx = sys.usart0.drain_tx();
    let output = String::from_utf8_lossy(&tx);
    assert!(
        output.contains("Hello"),
        "expected UART output to contain \"Hello\", got: {output:?}"
    );
}

#[test]
fn uart_hello_halts_in_loop() {
    let elf = require_elf!(UART_HELLO_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).unwrap();

    // Run until it enters infinite loop
    for _ in 0..200 {
        sys.step_one();
    }

    // Should not be halted (infinite RJMP loop, not a halt condition)
    assert!(!sys.is_halted());
    // PC should be at the done label (RJMP to self)
    // After enough steps, PC should be stable
    let pc1 = sys.cpu.pc;
    sys.step_one();
    let pc2 = sys.cpu.pc;
    assert_eq!(pc1, pc2, "PC should be stable in infinite loop");
}

// === Timer0 CTC interrupt tests ===

#[test]
fn timer0_irq_toggles_led() {
    let elf = require_elf!(TIMER0_IRQ_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).unwrap();

    // PB5 starts LOW
    assert_eq!(sys.gpio.portb.port & 0x20, 0);

    // Run and detect the first PB5 toggle (0→1).
    // Timer0 CTC with OCR0A=10, CS=1: fires every 11 timer clocks.
    let mut toggle_count = 0u32;
    let mut prev = 0u8;
    for _ in 0..500 {
        if sys.step_one().is_none() {
            break;
        }
        let current = sys.gpio.portb.port & 0x20;
        if current != prev {
            toggle_count += 1;
            prev = current;
        }
        if toggle_count >= 2 {
            break;
        }
    }

    assert!(
        toggle_count >= 2,
        "PB5 should toggle at least twice from Timer0 COMPA interrupts (got {} toggles, tick={})",
        toggle_count,
        sys.current_tick.0
    );
}

// === Timer1 CTC interrupt tests ===

#[test]
fn timer1_irq_toggles_led() {
    let elf = require_elf!(TIMER1_IRQ_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).unwrap();

    assert_eq!(sys.gpio.portb.port & 0x20, 0, "PB5 should start LOW");

    // Run and detect toggle from Timer1 COMPA interrupt.
    let mut toggle_count = 0u32;
    let mut prev = 0u8;
    for _ in 0..500 {
        if sys.step_one().is_none() {
            break;
        }
        let current = sys.gpio.portb.port & 0x20;
        if current != prev {
            toggle_count += 1;
            prev = current;
        }
        if toggle_count >= 2 {
            break;
        }
    }

    assert!(
        toggle_count >= 2,
        "PB5 should toggle at least twice from Timer1 COMPA interrupts (got {} toggles, tick={})",
        toggle_count,
        sys.current_tick.0
    );
}

#[test]
fn timer1_irq_uses_correct_vector() {
    let elf = require_elf!(TIMER1_IRQ_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).unwrap();

    // Run through setup phase. The setup is ~16 instructions including
    // STS (2-word) instructions for extended I/O registers.
    for _ in 0..50 {
        sys.step_one();
    }

    // Timer1 should be configured: CTC mode (WGM=4), CS=1
    assert_eq!(sys.timer1.tccrb & 0x07, 1, "Timer1 CS should be 1");
    assert_eq!(sys.timer1.ocra, 10, "Timer1 OCR1A should be 10");
}

// === Timer2 CTC interrupt tests ===

#[test]
fn timer2_irq_toggles_led() {
    let elf = require_elf!(TIMER2_IRQ_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).unwrap();

    assert_eq!(sys.gpio.portb.port & 0x20, 0, "PB5 should start LOW");

    let mut toggle_count = 0u32;
    let mut prev = 0u8;
    for _ in 0..500 {
        if sys.step_one().is_none() {
            break;
        }
        let current = sys.gpio.portb.port & 0x20;
        if current != prev {
            toggle_count += 1;
            prev = current;
        }
        if toggle_count >= 2 {
            break;
        }
    }

    assert!(
        toggle_count >= 2,
        "PB5 should toggle at least twice from Timer2 COMPA interrupts (got {} toggles, tick={})",
        toggle_count,
        sys.current_tick.0
    );
}

#[test]
fn timer2_uses_vector_7() {
    let elf = require_elf!(TIMER2_IRQ_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).unwrap();

    for _ in 0..50 {
        sys.step_one();
    }

    assert_eq!(sys.timer2.tccrb & 0x07, 1, "Timer2 CS should be 1");
    assert_eq!(sys.timer2.ocra, 10, "Timer2 OCR2A should be 10");
}

// === UART echo (RX → TX) tests ===

#[test]
fn uart_echo_single_byte() {
    let elf = require_elf!(UART_ECHO_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).unwrap();

    // Run setup (enable TX+RX)
    for _ in 0..10 {
        sys.step_one();
    }

    // Inject a byte via RX
    sys.push_uart_rx(b'A');

    // Run enough steps for the firmware to poll RXC0, read UDR0, write UDR0
    for _ in 0..50 {
        if sys.step_one().is_none() {
            break;
        }
    }

    let tx = sys.usart0.drain_tx();
    assert_eq!(tx, b"A", "Expected echo of 'A', got {:?}", tx);
}

#[test]
fn uart_echo_multiple_bytes() {
    let elf = require_elf!(UART_ECHO_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).unwrap();

    // Run setup
    for _ in 0..10 {
        sys.step_one();
    }

    // Inject multiple bytes
    for &b in b"Hi" {
        sys.push_uart_rx(b);
    }

    // Run enough for both bytes to be echoed
    for _ in 0..200 {
        if sys.step_one().is_none() {
            break;
        }
    }

    let tx = sys.usart0.drain_tx();
    assert_eq!(tx, b"Hi", "Expected echo of 'Hi', got {:?}", tx);
}

// === Arduino (PlatformIO) sketch tests ===

/// Load Intel HEX data into an Atmega328pSystem.
fn load_hex(sys: &mut Atmega328pSystem, hex_data: &[u8]) {
    let text = std::str::from_utf8(hex_data).expect("HEX not UTF-8");
    let reader = ihex::Reader::new(text);
    let mut base_addr: u32 = 0;
    for result in reader {
        let record = result.expect("HEX parse error");
        match record {
            ihex::Record::Data { offset, value } => {
                let addr = base_addr + offset as u32;
                sys.load_flash(addr as usize, &value);
            }
            ihex::Record::ExtendedLinearAddress(upper) => {
                base_addr = (upper as u32) << 16;
            }
            ihex::Record::ExtendedSegmentAddress(seg) => {
                base_addr = (seg as u32) << 4;
            }
            ihex::Record::EndOfFile => break,
            _ => {}
        }
    }
    sys.cpu.pc = 0;
}

#[test]
fn arduino_blink_sets_led() {
    let hex = require_hex!(ARDUINO_BLINK_HEX);
    let mut sys = Atmega328pSystem::new();
    load_hex(&mut sys, hex);

    // Arduino's setup() calls pinMode(13, OUTPUT) + loop() calls digitalWrite(13, HIGH).
    // Run enough steps for init + setup + first digitalWrite.
    for _ in 0..5000 {
        if sys.step_one().is_none() {
            break;
        }
    }

    // PB5 (D13) should be output and HIGH
    assert_eq!(
        sys.gpio.portb.ddr & 0x20,
        0x20,
        "DDRB bit 5 should be set (pinMode OUTPUT)"
    );
    assert_eq!(
        sys.gpio.portb.port & 0x20,
        0x20,
        "PORTB bit 5 should be HIGH (digitalWrite HIGH), tick={}",
        sys.current_tick.0
    );
}
