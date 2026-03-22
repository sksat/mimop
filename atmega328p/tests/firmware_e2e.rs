//! AVR firmware integration tests.
//!
//! Builds AVR assembly firmware using clang and runs it on the emulator.
//! Skips gracefully if clang with AVR support is not available.

use essiun_atmega328p::system::Atmega328pSystem;
use essiun_core::time::Tick;
use std::sync::LazyLock;

const MANIFEST_DIR: &str = env!("CARGO_MANIFEST_DIR");

static BLINK_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "blink"));

static UART_HELLO_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "uart_hello"));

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
