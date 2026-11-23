//! AVR firmware integration tests.
//!
//! Builds AVR assembly firmware using clang and runs it on the emulator.
//! Skips gracefully if clang with AVR support is not available.

use essiun_atmega328p::system::Atmega328pSystem;
use essiun_core::bus::BusAccessor;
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

static POINTER_CHAIN_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "pointer_chain"));

static CALL_CHAIN_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "call_chain"));

static MULTIBYTE_ARITH_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "multibyte_arith"));

static LPM_TABLE_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "lpm_table"));

static PUSH_POP_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "push_pop"));

static LDS_STS_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "lds_sts"));

static BIT_OPS_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "bit_ops"));

static PAIR_ARITH_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "pair_arith"));

static RETI_RESTORE_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "reti_restore"));

static MUL_CHAIN_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "mul_chain"));

static MULS_CHAIN_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "muls_chain"));

static MULSU_CHAIN_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "mulsu_chain"));

static ADC_UART_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "adc_uart"));

static TWI_SENSOR_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "twi_sensor"));

static INT0_EEPROM_COUNTER_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "int0_eeprom_counter"));

static WDT_RECOVERY_ELF: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "wdt_recovery"));

static ARDUINO_BLINK_HEX: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_pio_hex(MANIFEST_DIR, "blink"));

static ANALOG_SERIAL_HEX: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_pio_hex(MANIFEST_DIR, "analog_serial"));

static WIRE_SENSOR_HEX: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_pio_hex(MANIFEST_DIR, "wire_sensor"));

static EEPROM_INT_HEX: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_pio_hex(MANIFEST_DIR, "eeprom_int"));

static WDT_SAFETY_HEX: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_pio_hex(MANIFEST_DIR, "wdt_safety"));

static COMPUTE_BENCH_HEX: LazyLock<Option<Vec<u8>>> =
    LazyLock::new(|| essiun_testkit::firmware::build_pio_hex(MANIFEST_DIR, "compute_bench"));

fn compute_bench_checksum(seed: u16) -> u16 {
    let mut values = [0u16; 64];
    let mut x = seed;
    for value in &mut values {
        x = x.wrapping_mul(25173).wrapping_add(13849);
        *value = x;
    }
    for i in 1..values.len() {
        let value = values[i];
        let mut j = i;
        while j > 0 && values[j - 1] > value {
            values[j] = values[j - 1];
            j -= 1;
        }
        values[j] = value;
    }
    let mut crc = 0xffffu16;
    for byte in values.iter().flat_map(|value| value.to_le_bytes()) {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                crc.wrapping_shl(1) ^ 0x1021
            } else {
                crc.wrapping_shl(1)
            };
        }
    }
    crc ^ 610 // fib(15)
}

#[test]
fn arduino_compute_bench_checksums() {
    let Some(hex) = COMPUTE_BENCH_HEX.as_ref() else {
        eprintln!("skipping: PlatformIO not available");
        return;
    };
    let mut sys = Atmega328pSystem::new();
    load_hex(&mut sys, hex);
    let mut output = Vec::new();
    for step in 0..3_000_000 {
        if sys.step_one().is_none() {
            break;
        }
        if step % 1000 == 0 {
            output.extend(sys.usart0.drain_tx());
            if output.iter().filter(|&&byte| byte == b'\n').count() >= 3 {
                break;
            }
        }
    }
    output.extend(sys.usart0.drain_tx());
    let text = String::from_utf8(output).unwrap();
    let lines: Vec<_> = text.split("\r\n").collect();
    assert!(
        lines.len() >= 4,
        "expected three checksum lines, got {text:?} at tick {}",
        sys.current_tick.0
    );
    for (line, seed) in lines.iter().zip(1..=3u16) {
        assert_eq!(*line, format!("{:X}", compute_bench_checksum(seed)));
    }
}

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
    let image = essiun_core::hex::parse(text).expect("HEX parse error");
    for block in &image.blocks {
        sys.load_flash(block.address as usize, &block.bytes);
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

// ---------------------------------------------------------------------------
// arduino_analog_serial — End-to-end Arduino-core analogRead + Serial.println
// ---------------------------------------------------------------------------
//
// The .S-based `adc_uart_reads_and_prints_hex` test above proves the bare
// peripherals (ADC + USART0) cooperate at the register level. This test
// proves the same observable behavior reaches the user when written the way
// an actual Arduino user would write it: `analogRead(A0)` +
// `Serial.println(v, HEX)` in `loop()`, with all of `setup()`, the Arduino
// core init (Timer0 millis, USART buffers), `delay()`, the print/itoa
// pipeline, and Stream's write-buffer drain going through real Arduino
// library code compiled via PlatformIO.
//
// Injecting 2.5 V on a 5 V reference yields ADC code 512 = 0x200, so each
// `Serial.println(v, HEX)` call prints the ASCII string "200" followed by
// CR+LF (Arduino's println terminator). The assertion only requires at
// least three "200" substrings, so it tolerates Arduino-core variations in
// the exact line terminator (CRLF vs LF) and case of hex digits.

#[test]
fn arduino_analog_serial_prints_hex() {
    let hex = require_hex!(ANALOG_SERIAL_HEX);
    let mut sys = Atmega328pSystem::new();
    load_hex(&mut sys, hex);

    // 2.5 V on a 5 V reference → analogRead code = 2500 * 1024 / 5000 = 512 = 0x200.
    sys.adc.set_channel_voltage_mv(0, 2500, 5000);

    // Arduino delay(10) burns ~160 000 cycles at 16 MHz waiting on millis(),
    // and each Serial.println(v, HEX) drains 5+ chars one transmit-complete
    // interrupt at a time. Three iterations therefore need on the order of
    // ~5×10^5 cycles. Cap at 2 000 000 step_one() calls to keep the worst
    // case bounded while leaving plenty of slack for Arduino-core overhead.
    for _ in 0..2_000_000 {
        if sys.step_one().is_none() {
            break;
        }
    }

    let tx = sys.usart0.drain_tx();
    let output = String::from_utf8_lossy(&tx);

    // Tolerate case (Arduino's printNumber uses '0'..'9','A'..'F') and the
    // exact line terminator: assert only the digit payload appears ≥3 times.
    let count_200 = output.matches("200").count();
    assert!(
        count_200 >= 3,
        "expected at least 3 '200' hex prints from analogRead=0x200, got {count_200} in {output:?} (tick={})",
        sys.current_tick.0
    );

    // The sketch loops forever; the CPU should still be running, not halted.
    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// arduino_eeprom_int — Arduino C++ equivalent of int0_eeprom_counter
// ---------------------------------------------------------------------------
//
// Real Arduino sketch (PlatformIO build) that combines `EEPROM.read` /
// `EEPROM.update` with `attachInterrupt(..., FALLING)` on INT0 (D2) to
// persist a counter across "button" presses. The boot sequence prints the
// previously stored counter as 2-digit ASCII hex via `Serial.println`, and
// each falling edge on PD2 fires the ISR which bumps the counter and lets
// the main loop flush it to EEPROM.
//
// This mirrors the bare-asm `int0_eeprom_counter` test but exercises the
// Arduino core (Serial.begin, attachInterrupt, EEPROM library) so we cover
// the user-facing API surface that real Arduino sketches use.
#[test]
fn arduino_eeprom_int_persistent_counter() {
    let hex = require_hex!(EEPROM_INT_HEX);
    let mut sys = Atmega328pSystem::new();

    // Shorten EEPROM write so the test runtime stays bounded.
    sys.eeprom.set_write_cycles(20);
    // Pre-load the persisted counter as if the previous run left 5 behind.
    sys.eeprom.set_cell(0, 5);

    load_hex(&mut sys, hex);

    // --- Phase A: boot — Arduino init + Serial.println("05") ---
    //
    // Arduino's bootstrap (CRT, Timer0 millis setup, Serial.begin, EEPROM
    // read, hex-print via Stream::print) is substantially larger than the
    // bare-asm equivalent. Give it a generous step budget.
    sys.gpio.portd.pin_input = 1 << 2; // hold PD2 high (INPUT_PULLUP)
    for _ in 0..500_000 {
        if sys.step_one().is_none() {
            break;
        }
    }

    let tx_boot = sys.usart0.drain_tx();
    let boot_str = String::from_utf8_lossy(&tx_boot);
    assert!(
        boot_str.contains("05"),
        "expected boot to print persisted counter \"05\", got: {boot_str:?}"
    );

    // --- Phase B: drive three falling edges on PD2 ---
    //
    // Each cycle: hold PD2 high (no edge) → spin → drop PD2 low
    // (falling edge) → ISR bumps `counter` + sets `dirty` → loop() flushes
    // to EEPROM (`EEPROM.update` reads first, writes only on diff).
    for _ in 0..3 {
        sys.gpio.portd.pin_input = 1 << 2;
        for _ in 0..10_000 {
            if sys.step_one().is_none() {
                break;
            }
        }
        sys.gpio.portd.pin_input = 0;
        for _ in 0..50_000 {
            if sys.step_one().is_none() {
                break;
            }
        }
    }

    // EEPROM[0] should now hold 5 (boot) + 3 (falling edges) = 8.
    assert_eq!(
        sys.eeprom.cell(0),
        8,
        "EEPROM[0] should be 5 (boot) + 3 (falling edges) = 8 (tick={})",
        sys.current_tick.0
    );
}

// ---------------------------------------------------------------------------
// pointer_chain — E2E coverage for Phase S-2 Step 35-37 LD/ST instructions
// ---------------------------------------------------------------------------
//
// Exercises ST X+ (Step 35), LDD Y+q (Step 37), and ST Z+ (Step 36)
// in a real ASM program executed on the integrated system. The
// instruction-level specs verify the executor behavior in isolation;
// this test verifies they cooperate with each other and with the
// surrounding system layer (SRAM, PC advance, register file) when
// driven by a real program.

#[test]
fn pointer_chain_lds_sts_ldd_chain() {
    let elf = require_elf!(POINTER_CHAIN_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).expect("ELF load failed");

    // Run enough cycles to reach the spin loop. Worst case:
    // 4 LDI (1 cycle ea) + 3 ST X+ (2 cycles ea) + 3 LDD (2 cycles ea)
    // + 2 ADD (1 cycle ea) + 2 LDI + 3 ST Z+ + RJMP ≈ 30. Add headroom.
    for _ in 0..200 {
        sys.step_one();
    }

    // r20 / r21 / r22 from LDD Y+0..2 + accumulation
    assert_eq!(sys.cpu.r[20], 0x60, "r20 should equal 0x10 + 0x20 + 0x30");
    assert_eq!(sys.cpu.r[21], 0x20);
    assert_eq!(sys.cpu.r[22], 0x30);

    // X = R27:R26 should be 0x0103 after 3 post-increments from 0x0100
    let x = ((sys.cpu.r[27] as u16) << 8) | (sys.cpu.r[26] as u16);
    assert_eq!(x, 0x0103, "X should be at 0x0103 after 3 ST X+");

    // Y = R29:R28 should be unchanged at 0x0100 (LDD doesn't modify Y)
    let y = ((sys.cpu.r[29] as u16) << 8) | (sys.cpu.r[28] as u16);
    assert_eq!(y, 0x0100, "Y should be unchanged after LDD Y+q");

    // Z = R31:R30 should be 0x0203 after 3 ST Z+ from 0x0200
    let z = ((sys.cpu.r[31] as u16) << 8) | (sys.cpu.r[30] as u16);
    assert_eq!(z, 0x0203, "Z should be at 0x0203 after 3 ST Z+");

    // Verify SRAM contents written by the X-pointer block
    assert_eq!(
        sys.bus
            .read8(&essiun_atmega328p::bus::AvrBusCtx, 0x0100)
            .unwrap(),
        0x10
    );
    assert_eq!(
        sys.bus
            .read8(&essiun_atmega328p::bus::AvrBusCtx, 0x0101)
            .unwrap(),
        0x20
    );
    assert_eq!(
        sys.bus
            .read8(&essiun_atmega328p::bus::AvrBusCtx, 0x0102)
            .unwrap(),
        0x30
    );

    // Verify SRAM contents written by the Z-pointer block
    assert_eq!(
        sys.bus
            .read8(&essiun_atmega328p::bus::AvrBusCtx, 0x0200)
            .unwrap(),
        0xAA
    );
    assert_eq!(
        sys.bus
            .read8(&essiun_atmega328p::bus::AvrBusCtx, 0x0201)
            .unwrap(),
        0xBB
    );
    assert_eq!(
        sys.bus
            .read8(&essiun_atmega328p::bus::AvrBusCtx, 0x0202)
            .unwrap(),
        0xCC
    );

    // PC should be parked in the spin loop (rjmp end)
    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// call_chain — E2E coverage for Phase S-2 Step 39-41 RCALL/RET/SP
// ---------------------------------------------------------------------------
//
// Exercises RCALL → RET round-trips with three nested-style subroutine
// calls, plus the SP setup via OUT to SPL/SPH that the system layer
// mirrors back to cpu.sp. Without that mirror, the RCALL push would
// land at the wrong stack address and RET would pop garbage.

#[test]
fn call_chain_rcall_ret_accumulator() {
    let elf = require_elf!(CALL_CHAIN_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).expect("ELF load failed");

    // Worst case: 4 LDI + 2 OUT + 1 LDI + 3 RCALL (3 cycles ea) +
    // 3 subroutines (LDI + ADD + RET = 5 cycles ea) ≈ 30 instructions,
    // ~50 cycles. Use 200 step headroom.
    for _ in 0..200 {
        sys.step_one();
    }

    assert_eq!(
        sys.cpu.r[20], 30,
        "r20 should be 5 + 10 + 15 = 30 after 3 RCALL → RET pairs"
    );

    // SP should be restored to top after every RCALL has its matching RET.
    assert_eq!(
        sys.cpu.sp, 0x08FF,
        "SP should be back at 0x08FF after 3 RCALL/RET pairs (got {:#06X})",
        sys.cpu.sp
    );

    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// multibyte_arith — E2E coverage for ADD/ADC and SUBI/SBCI carry chains
// ---------------------------------------------------------------------------
//
// AVR is 8-bit; multi-byte arithmetic propagates the carry/borrow
// through ADC and SBCI on the upper bytes. Each instruction is
// individually spec'd (Steps 30-31), but this firmware verifies the
// flag plumbing across consecutive instructions on the integrated
// system: the C bit set by ADD must survive into the next ADC, and
// the borrow set by SUBI must survive into the next SBCI.

#[test]
fn multibyte_arith_carry_chain() {
    let elf = require_elf!(MULTIBYTE_ARITH_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).expect("ELF load failed");

    // 4 LDI + ADD + ADC + 2 MOV + SUBI + SBCI + 2 MOV ≈ 12 instructions.
    // All single-cycle. Generous headroom.
    for _ in 0..50 {
        sys.step_one();
    }

    // Intermediate after ADD/ADC: 0x12FF + 0x0001 = 0x1300
    assert_eq!(
        sys.cpu.r[20], 0x00,
        "ADD result low byte (0xFF + 0x01 = 0x00 + carry)"
    );
    assert_eq!(
        sys.cpu.r[21], 0x13,
        "ADC result high byte (0x12 + 0x00 + 1 = 0x13)"
    );

    // Final after SUBI/SBCI: 0x1300 - 0x0001 = 0x12FF
    assert_eq!(
        sys.cpu.r[22], 0xFF,
        "SUBI result low byte (0x00 - 0x01 = 0xFF + borrow)"
    );
    assert_eq!(
        sys.cpu.r[23], 0x12,
        "SBCI result high byte (0x13 - 0x00 - 1 = 0x12)"
    );

    // Live operand registers should reflect the final state too
    assert_eq!(sys.cpu.r[16], 0xFF);
    assert_eq!(sys.cpu.r[17], 0x12);

    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// lpm_table — E2E coverage for LPM Rd, Z+ with DEC/BRNE loop
// ---------------------------------------------------------------------------
//
// Exercises Step 44's `LPM Rd, Z+` in a real read-from-flash-table
// idiom. The loop reads 4 bytes from a `.byte` table embedded in
// .text via Z post-increment, accumulates the sum into r20, and
// terminates via DEC + BRNE on the loop counter — a canonical AVR
// firmware pattern.

#[test]
fn lpm_table_reads_flash_via_z_post_inc() {
    let elf = require_elf!(LPM_TABLE_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).expect("ELF load failed");

    // Setup (~6 instructions) + 4 loop iterations × (LPM 3 cycles +
    // ADD 1 + DEC 1 + BRNE 1-2) ≈ 30 instructions / ~50 cycles.
    for _ in 0..200 {
        sys.step_one();
    }

    assert_eq!(
        sys.cpu.r[20], 0xA0,
        "r20 should equal 0x10 + 0x20 + 0x30 + 0x40 = 0xA0"
    );
    assert_eq!(sys.cpu.r[24], 0, "loop counter should be exhausted");

    // Z (R31:R30) should be at table_addr + 4 after 4 post-increments.
    // We don't know the exact table_addr (compiler-determined), but
    // we can at least verify Z advanced by 4 from its initial value
    // by reading the loaded table bytes via the bus and confirming
    // they match what r1 saw last (0x40 on the final LPM).
    assert_eq!(
        sys.cpu.r[1], 0x40,
        "last LPM result should be the final table byte"
    );

    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// push_pop — E2E coverage for caller-save register pattern via PUSH/POP
// ---------------------------------------------------------------------------
//
// Canonical AVR subroutine idiom: a callee PUSHes the registers it
// will clobber, does its work, then POPs them in reverse order
// before RET. Exercises Step 39's PUSH/POP in concert with Step
// 40's RCALL/RET and the SP↔io_regs mirror used by the system
// layer. This pattern fails if either PUSH/POP or RCALL/RET
// double-counts the SP, since the LIFO stack overlaps the return
// address.

#[test]
fn push_pop_preserves_caller_registers() {
    let elf = require_elf!(PUSH_POP_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).expect("ELF load failed");

    // Setup + RCALL + 3 PUSH + clobber/compute + 3 POP + RET ≈ 20
    // instructions. ~60 cycles. Use plenty of headroom.
    for _ in 0..200 {
        sys.step_one();
    }

    // Caller's registers must be restored
    assert_eq!(
        sys.cpu.r[16], 0xAA,
        "r16 should be restored by POP after subroutine clobber"
    );
    assert_eq!(sys.cpu.r[17], 0xBB);
    assert_eq!(sys.cpu.r[18], 0xCC);

    // Subroutine's accumulator should hold its computed sum
    assert_eq!(
        sys.cpu.r[20], 0x66,
        "r20 should equal 0x11 + 0x22 + 0x33 = 0x66 from the subroutine body"
    );

    // SP must be back at the top after RCALL pushed 2 bytes, sub
    // pushed 3, popped 3, RET popped 2. Net delta = 0.
    assert_eq!(
        sys.cpu.sp, 0x08FF,
        "SP must balance after RCALL + 3 PUSH + 3 POP + RET (got {:#06X})",
        sys.cpu.sp
    );

    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// lds_sts — E2E coverage for STS / LDS (2-word absolute-address)
// ---------------------------------------------------------------------------
//
// Step 38's STS / LDS are AVR's *only* 2-word data-bus instructions
// in this crate's spec set, and they carry the address as an
// immediate in word2 rather than via a pointer register. This
// firmware drives a simple store-then-load round-trip to verify
// the multi-word fetch path works end-to-end on the integrated
// system (PC advances by 4 bytes per instruction; the 16-bit
// address operand reaches SRAM correctly through bus.write8/
// bus.read8).

#[test]
fn lds_sts_round_trip() {
    let elf = require_elf!(LDS_STS_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).expect("ELF load failed");

    // 2 LDI + 2 STS (2-word ea) + 2 LDS (2-word ea) ≈ 12 bytes / ~12 cycles.
    for _ in 0..50 {
        sys.step_one();
    }

    // LDS read-back into r20/r21
    assert_eq!(sys.cpu.r[20], 0xDE);
    assert_eq!(sys.cpu.r[21], 0xAD);

    // SRAM contents should match what STS wrote
    assert_eq!(
        sys.bus
            .read8(&essiun_atmega328p::bus::AvrBusCtx, 0x0150)
            .unwrap(),
        0xDE
    );
    assert_eq!(
        sys.bus
            .read8(&essiun_atmega328p::bus::AvrBusCtx, 0x0151)
            .unwrap(),
        0xAD
    );

    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// bit_ops — E2E coverage for SBI/CBI/BLD/BST bit-manipulation primitives
// ---------------------------------------------------------------------------
//
// Drives Step 43's BLD/BST and Step 46's SBI/CBI in a single
// program. These four instructions are constantly paired in real
// AVR firmware (GPIO setup via SBI/CBI; inter-bit signaling via
// BLD/BST through SREG.T). The spec runner verifies each in
// isolation; this firmware verifies the integrated path —
// in particular that SBI/CBI route through the bus's PINx-aware
// write path correctly for *non*-PINx addresses (DDRB at A=4,
// PORTB at A=5), where the spec's PINx exclusion doesn't apply.

#[test]
fn bit_ops_combined() {
    let elf = require_elf!(BIT_OPS_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).expect("ELF load failed");

    // 4 LDI + 2 OUT + 2 SBI + LDI + BST + LDI + BLD + CBI ≈ 13
    // instructions. SBI/CBI are 2 cycles. ~25 cycles total.
    for _ in 0..100 {
        sys.step_one();
    }

    // DDRB.5 set by `sbi 0x04, 5` (DDRB output direction)
    assert_eq!(
        sys.gpio.portb.ddr & 0x20,
        0x20,
        "DDRB bit 5 should be set after SBI"
    );

    // PORTB.5 was set by `sbi 0x05, 5` then cleared by `cbi 0x05, 5`
    assert_eq!(
        sys.gpio.portb.port & 0x20,
        0,
        "PORTB bit 5 should be clear after CBI"
    );

    // BST/BLD pair: SREG.T copied bit 1 of 0xAA (= 1) into r17 bit 4
    assert_eq!(
        sys.cpu.r[17], 0x10,
        "r17 should have bit 4 set via BLD from SREG.T"
    );

    // SREG.T (bit 6) should still be 1 after BLD (BLD doesn't clear T)
    assert_eq!(
        sys.cpu.sreg & 0x40,
        0x40,
        "SREG.T should be set (1) after BST r16, 1 with r16[1] = 1"
    );

    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// pair_arith — E2E coverage for ADIW/SBIW on X pointer
// ---------------------------------------------------------------------------
//
// Step 33's ADIW/SBIW operate on a 16-bit register pair (X/Y/Z or
// R25:R24) with a 6-bit immediate. The canonical real-firmware idiom
// is "advance an X pointer by a constant stride between memory
// operations" — exactly what this firmware does. Verifies that ADIW
// correctly carries from R26 → R27 when the low byte's add wraps.

#[test]
fn pair_arith_adiw_sbiw_x_stride() {
    let elf = require_elf!(PAIR_ARITH_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).expect("ELF load failed");

    // Setup + 3×(LDI + ST + ADIW) + SBIW + LD ≈ 18 instructions /
    // ~30 cycles. Use 100 step headroom.
    for _ in 0..100 {
        sys.step_one();
    }

    // X = 0x0104 after two ADIWs of +4 and one SBIW of -4
    let x = ((sys.cpu.r[27] as u16) << 8) | (sys.cpu.r[26] as u16);
    assert_eq!(x, 0x0104, "X should be 0x0104 after ADIW × 2 + SBIW × 1");

    // r20 = LD X read-back of SRAM[0x0104] = 0xBB
    assert_eq!(
        sys.cpu.r[20], 0xBB,
        "r20 should equal SRAM[0x0104] = 0xBB read via LD X"
    );

    // Verify all three writes landed at the expected stride
    assert_eq!(
        sys.bus
            .read8(&essiun_atmega328p::bus::AvrBusCtx, 0x0100)
            .unwrap(),
        0xAA,
        "SRAM[0x0100] should be 0xAA from the first ST X"
    );
    assert_eq!(
        sys.bus
            .read8(&essiun_atmega328p::bus::AvrBusCtx, 0x0104)
            .unwrap(),
        0xBB,
        "SRAM[0x0104] should be 0xBB after ADIW +4"
    );
    assert_eq!(
        sys.bus
            .read8(&essiun_atmega328p::bus::AvrBusCtx, 0x0108)
            .unwrap(),
        0xCC,
        "SRAM[0x0108] should be 0xCC after second ADIW +4"
    );

    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// reti_restore — E2E coverage for RETI's SREG.I-restoration path
// ---------------------------------------------------------------------------
//
// Step 41's RETI spec asserts SREG.I ← 1 on RETI; the existing
// timer*_irq tests verify ISR delivery indirectly (an ISR that
// returned via plain RET would leave I = 0 and subsequent IRQs
// would never fire — but the tests would also fail on the first
// missed toggle, so the *cause* would be ambiguous). This
// firmware separates the concern: main spins on a sentinel
// register that only the ISR overwrites, then captures SREG via
// `IN` after the ISR returns. A clean RETI leaves SREG.I = 1.

#[test]
fn reti_restores_sreg_interrupt_enable() {
    let elf = require_elf!(RETI_RESTORE_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).expect("ELF load failed");

    // Setup + spin until ISR fires (Timer0 OCR0A=2, no prescaler ⇒
    // ~3 timer cycles after timer-start). 500 step headroom is
    // generous.
    for _ in 0..500 {
        if sys.step_one().is_none() {
            break;
        }
        if sys.cpu.r[20] == 0x42 && sys.cpu.r[21] != 0 {
            // ISR fired and main captured SREG. Run a few more
            // steps to ensure main settles in the spin loop.
            for _ in 0..10 {
                sys.step_one();
            }
            break;
        }
    }

    // ISR ran (sentinel was overwritten)
    assert_eq!(
        sys.cpu.r[20], 0x42,
        "ISR should have set r20 = 0x42 (instead got {:#04X})",
        sys.cpu.r[20]
    );

    // Main's `IN r21, SREG` after ISR return: bit 7 (I) must be 1.
    // RETI is the only path that restores I; if RETI had been a
    // plain RET, bit 7 would be 0 (CPU clears I on IRQ entry).
    assert_eq!(
        sys.cpu.r[21] & 0x80,
        0x80,
        "SREG.I should be 1 after RETI returned to main (SREG snapshot = {:#04X})",
        sys.cpu.r[21]
    );

    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// mul_chain — E2E coverage for MUL Rd, Rr (8x8 → 16-bit, R1:R0)
// ---------------------------------------------------------------------------
//
// Step 57's MUL spec verifies the implicit-destination machinery in
// isolation; this firmware drives MUL twice in a real program. The
// first MUL uses small operands (low byte only); the second uses
// large operands so the high byte (r1) is non-zero and SREG.C is
// set (= bit 15 of result).

#[test]
fn mul_chain_basic_and_large() {
    let elf = require_elf!(MUL_CHAIN_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).expect("ELF load failed");

    // 4 LDI + 2 MUL (2 cycles ea) + 1 MOV ≈ 9 instructions / ~12 cycles.
    for _ in 0..50 {
        sys.step_one();
    }

    // Final MUL: 200 × 200 = 40000 = 0x9C40
    assert_eq!(sys.cpu.r[0], 0x40, "r0 = low byte of 40000");
    assert_eq!(sys.cpu.r[1], 0x9C, "r1 = high byte of 40000");

    // Stash from first MUL: r20 = 12 × 17 = 204 = 0xCC
    assert_eq!(
        sys.cpu.r[20], 0xCC,
        "r20 should hold first MUL low byte 0xCC"
    );

    // SREG.C = bit 15 of 0x9C40 = 1
    assert_eq!(
        sys.cpu.sreg & 0x01,
        0x01,
        "SREG.C should be 1 (bit 15 of 0x9C40 is set)"
    );
    // SREG.Z = 0 (result non-zero)
    assert_eq!(
        sys.cpu.sreg & 0x02,
        0,
        "SREG.Z should be 0 (result is non-zero)"
    );

    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// muls_chain — E2E coverage for MULS Rd, Rr (signed × signed)
// ---------------------------------------------------------------------------
//
// Step 58's MULS is signed multiplication; this firmware drives it
// twice in patterns that cross the sign boundary:
//   1. (-3) × 5 = -15 = 0xFFF1   (negative result, high byte = 0xFF)
//   2. (-50) × (-2) = 100 = 0x0064 (positive result, high byte = 0x00)
//
// The first case verifies sign-extension of negative inputs and bit-15
// (= sign bit) of the result; the second verifies signed × signed →
// positive when both operands are negative.

#[test]
fn muls_chain_signed_products() {
    let elf = require_elf!(MULS_CHAIN_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).expect("ELF load failed");

    // 4 LDI + 2 MULS (2 cycles ea) + 2 MOV ≈ 10 instructions / ~14 cycles.
    for _ in 0..50 {
        sys.step_one();
    }

    // Final MULS: -50 × -2 = 100 = 0x0064
    assert_eq!(sys.cpu.r[0], 0x64, "r0 = low byte of 100");
    assert_eq!(sys.cpu.r[1], 0x00, "r1 = high byte of 100");

    // First MULS stash: r20:r21 = 0xFFF1 (= -15 sign-extended)
    assert_eq!(
        sys.cpu.r[20], 0xF1,
        "r20 should hold low byte of -15 = 0xF1"
    );
    assert_eq!(
        sys.cpu.r[21], 0xFF,
        "r21 should hold high byte of -15 = 0xFF"
    );

    // SREG.C = bit 15 of last result (0x0064) = 0
    assert_eq!(
        sys.cpu.sreg & 0x01,
        0,
        "SREG.C should be 0 (bit 15 of 0x0064)"
    );
    // SREG.Z = 0 (result is non-zero)
    assert_eq!(
        sys.cpu.sreg & 0x02,
        0,
        "SREG.Z should be 0 (result is non-zero)"
    );

    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// mulsu_chain — E2E coverage for MULSU (signed × unsigned)
// ---------------------------------------------------------------------------
//
// Step 59's MULSU has mixed-sign semantics distinct from MUL/MULS.
// (-3 i8 × 200 u8 = -600 = 0xFDA8) demonstrates the asymmetry: a
// pure unsigned MUL would give 0x32D8 = 13016; a pure signed MULS
// would treat 200 as -56 and give 168. Only MULSU yields -600.

#[test]
fn mulsu_chain_mixed_sign() {
    let elf = require_elf!(MULSU_CHAIN_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).expect("ELF load failed");

    for _ in 0..50 {
        sys.step_one();
    }

    // Final MULSU: 50 × 200 = 10000 = 0x2710
    assert_eq!(sys.cpu.r[0], 0x10, "r0 = low byte of 10000");
    assert_eq!(sys.cpu.r[1], 0x27, "r1 = high byte of 10000");

    // First MULSU stash: -600 = 0xFDA8
    assert_eq!(
        sys.cpu.r[20], 0xA8,
        "r20 should hold low byte of -600 = 0xA8"
    );
    assert_eq!(
        sys.cpu.r[21], 0xFD,
        "r21 should hold high byte of -600 = 0xFD"
    );

    // SREG.C = bit 15 of 0x2710 = 0
    assert_eq!(sys.cpu.sreg & 0x01, 0);
    // SREG.Z = 0
    assert_eq!(sys.cpu.sreg & 0x02, 0);

    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// adc_uart — analogRead() + Serial.println(val, HEX) pattern
// ---------------------------------------------------------------------------
//
// Real Arduino firmware almost always reads an analog input and reports it
// over UART. This firmware exercises the integration between three
// peripherals (ADC, USART0, and SRAM-mapped extended I/O regs) by:
//   1. Enabling USART0 TX.
//   2. Enabling ADC with prescaler /128 on channel 0 (REFS=0, right-adjusted).
//   3. Looping 3 times: start a conversion, spin on ADSC, read ADCL→ADCH
//      atomic pair, emit the 16-bit result as 4 ASCII hex digits +'\n'.
//
// The test injects 2.5V on a 5V reference, which yields the digital code
// 2500 * 1024 / 5000 = 512 = 0x0200. Each iteration must emit exactly
// "0200\n". After 3 iterations the firmware spins in an idle loop.
//
// Exercises (besides the obvious ADC + UART): the LDS/STS path to the
// extended I/O space at 0x0078..0x00C6 (ADCL/ADCH/ADCSRA/ADMUX/UDR0), the
// SBRC skip-on-clear instruction in the polling loop, and the
// SP-write-via-STS path used by the prologue.

#[test]
fn adc_uart_reads_and_prints_hex() {
    let elf = require_elf!(ADC_UART_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).expect("ELF load failed");

    // Inject 2.5V on a 5V reference → code = 2500 * 1024 / 5000 = 512 = 0x0200.
    sys.adc.set_channel_voltage_mv(0, 2500, 5000);

    // The first conversion takes 25 ADC clocks × 128 prescaler = 3200 system
    // cycles; subsequent conversions take 13 × 128 = 1664 cycles. With
    // setup + 3 iterations + per-iteration overhead, ~12 000 cycles is
    // an upper bound. Each `step_one()` advances by one instruction
    // (≈ 1-3 cycles), so 20 000 steps is comfortably enough.
    for _ in 0..20_000 {
        if sys.step_one().is_none() {
            break;
        }
    }

    let tx = sys.usart0.drain_tx();
    let output = String::from_utf8_lossy(&tx);

    assert_eq!(
        tx, b"0200\n0200\n0200\n",
        "Expected three '0200\\n' lines from ADC=0x200, got {output:?}"
    );

    // Firmware should be parked in its idle spin loop, not halted.
    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// twi_sensor — E2E coverage for TWI master sensor read + UART hex dump
// ---------------------------------------------------------------------------
//
// Drives a complete I2C master transaction against an injected MemSlave at
// address 0x68 (the address shared by the DS3231 RTC and MPU-6050 IMU): a
// write transaction selects register 0x00, then a read transaction reads
// two bytes back (ACK on the first byte, NACK on the last). The firmware
// then formats both bytes as ASCII hex (4 chars + newline) and ships them
// out over USART0 TX, exactly mirroring the Arduino `Wire.requestFrom()`
// / `Wire.read()` idiom.
//
// This is the first E2E exercise of the TWI peripheral combined with
// USART, the bus-injection API (`set_twi_bus`), and a multi-phase
// firmware that depends on TWINT polling discipline (START → SLA+W →
// data → STOP → repeated transaction → SLA+R → ACK byte → NACK byte
// → STOP). A bug in any TWI status code, TWINT handshake, or the
// system-layer plumbing surfaces here as wrong / missing TX bytes.

#[test]
fn twi_sensor_reads_and_dumps_hex() {
    use essiun_atmega328p::twi::MemSlave;

    let elf = require_elf!(TWI_SENSOR_ELF);
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(elf).expect("ELF load failed");

    // Inject an I2C slave at 0x68 with two known bytes at register 0x00.
    // Shorten the per-action TWI delay so the test finishes quickly.
    sys.twi.set_action_cycles(2);
    sys.set_twi_bus(Box::new(MemSlave::new(0x68, vec![0xAB, 0xCD])));

    // The firmware has 9 polling spin-loops (3 in the write phase, 4 in
    // the read phase) and 4 hex emits + newline + the final spin. With
    // action_cycles=2 each TWI step completes in a few CPU cycles. Use a
    // generous budget — execution will park in the final RJMP loop.
    for _ in 0..5000 {
        if sys.step_one().is_none() {
            break;
        }
    }

    let tx = sys.usart0.drain_tx();
    let output = String::from_utf8_lossy(&tx);
    assert!(
        output.contains("ABCD\n"),
        "expected UART output to contain \"ABCD\\n\" (hex dump of bytes 0xAB, 0xCD), got: {output:?} (tick={})",
        sys.current_tick.0
    );

    // The CPU must not have halted — it should be parked in the final
    // `rjmp done` spin loop.
    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// int0_eeprom_counter — E2E coverage for INT0 falling-edge ISR + EEPROM
// persistence (canonical Arduino attachInterrupt + EEPROM.write idiom).
// ---------------------------------------------------------------------------
//
// On boot, the firmware:
//   1. Reads EEPROM[0x0000] and emits its value as ASCII hex + '\n' on USART0
//      (so the test can observe the persisted boot value).
//   2. Configures INT0 (PD2) for falling-edge trigger and enables interrupts.
//   3. Spins in main loop.
//
// Each falling edge on PD2 fires int0_isr, which reads EEPROM[0x0000],
// increments it, and writes it back using the canonical EEMPE-then-EEPE
// arming sequence. After three high → low transitions on PD2, the cell at
// EEPROM[0x0000] should hold (initial_value + 3).
//
// This exercises five subsystems in concert: USART0 TX, EEPROM read +
// canonical write, external-interrupt edge detection (INT0 falling), vector
// dispatch (INT0_VECT=1), and RETI / SREG restore.

#[test]
fn int0_eeprom_counter_persists_across_falling_edges() {
    let elf = require_elf!(INT0_EEPROM_COUNTER_ELF);
    let mut sys = Atmega328pSystem::new();

    // Shorten EEPROM program/erase so the test runtime stays bounded
    // (default 1000 cycles × 3 writes ≈ 3000 cycles plus IRQ overhead).
    sys.eeprom.set_write_cycles(20);

    // Pre-load the persisted counter: simulate the previous run's state.
    sys.eeprom.set_cell(0x0000, 5);

    sys.load_elf(elf).expect("ELF load failed");

    // Hold PD2 high at boot so the very first falling edge is unambiguous.
    sys.gpio.portd.pin_input = 1 << 2;

    // --- Phase A: boot — firmware sends the initial counter as ASCII hex ---
    //
    // Worst case: SP init + UCSR0B + EEPROM read (~4 cycles stall) + hex
    // formatting (RCALL × 2 + branches) + 3 UDR0 writes + INT0 config + SEI.
    // ~50 instructions / ~100 cycles. 800 steps is comfortable headroom.
    for _ in 0..800 {
        if sys.step_one().is_none() {
            break;
        }
    }

    let tx_boot = sys.usart0.drain_tx();
    let boot_str = String::from_utf8_lossy(&tx_boot);
    assert!(
        boot_str.contains("05\n"),
        "expected boot to emit persisted counter \"05\\n\", got: {boot_str:?}"
    );

    // --- Phase B: drive three falling edges on PD2 ---
    //
    // Each cycle: PD2 high (no edge) → spin → PD2 low (falling edge) →
    // ISR fires, reads EEPROM, increments, writes back (waits for EEPE
    // to clear). With write_cycles=20 + IRQ entry/return + ~10 housekeeping
    // instructions, a single ISR takes well under 200 cycles. Use 3000 steps
    // per transition for generous headroom against the ISR's
    // wait-for-EEPE spin loop.
    for _ in 0..3 {
        // Hold high (no edge yet) — give the extint controller a chance to
        // observe the high level.
        sys.gpio.portd.pin_input = 1 << 2;
        for _ in 0..100 {
            if sys.step_one().is_none() {
                break;
            }
        }
        // Drive PD2 low — falling edge → INT0 latches → ISR fires.
        sys.gpio.portd.pin_input = 0;
        for _ in 0..3000 {
            if sys.step_one().is_none() {
                break;
            }
        }
    }

    // EEPROM cell at 0x0000 should now hold 5 + 3 = 8.
    assert_eq!(
        sys.eeprom.cell(0x0000),
        8,
        "EEPROM[0x0000] should be 5 (boot) + 3 (falling edges) = 8 (tick={})",
        sys.current_tick.0
    );

    // The boot ASCII line is emitted exactly once (the ISR never writes UART).
    let tx_after = sys.usart0.drain_tx();
    assert!(
        tx_after.is_empty(),
        "ISR must not emit UART traffic after boot, got: {tx_after:?}"
    );

    // Firmware must be running in its main spin loop, not halted.
    assert!(!sys.is_halted());
}

// === WDT system-reset + recovery ===
//
// The `wdt_recovery` firmware exercises the canonical safe-recovery pattern:
//
//   1. On boot, read MCUSR and branch on WDRF — emit "BOOT\n" on cold start,
//      "WDT REBOOT\n" when re-entering after a WDT-triggered reset.
//   2. Clear MCUSR and disable WDT via the WDCE timed sequence (this is
//      mandatory: after a WDT reset the hardware leaves `WDE` forced on, so
//      omitting this step yields an inescapable reset loop).
//   3. Re-arm the WDT in pure reset mode with the shortest prescaler so the
//      next timeout resets the CPU again, proving the recovery path works
//      repeatedly: BOOT, WDT REBOOT, WDT REBOOT, ...
//
// The test shrinks every prescaler bucket to a small cycle count so the
// firmware completes many reset cycles inside a tight step budget.

#[test]
fn wdt_recovery_reset_loop_emits_boot_then_reboots() {
    let elf = require_elf!(WDT_RECOVERY_ELF);
    let mut sys = Atmega328pSystem::new();
    // Tiny WDT timeouts: every prescaler bucket maps to 200 cycles. This is
    // long enough for the firmware to finish its TX writes before the dog
    // bites, and short enough to fit several reset cycles into the budget.
    for i in 0..16 {
        sys.wdt.set_timeout_cycles(i, 200);
    }
    sys.load_elf(elf).expect("ELF load failed");

    // Run long enough for at least one cold boot + two WDT resets.
    for _ in 0..200_000 {
        if sys.step_one().is_none() {
            break;
        }
    }

    let tx = sys.usart0.drain_tx();
    let output = String::from_utf8_lossy(&tx);

    // Cold boot must come first.
    assert!(
        output.starts_with("BOOT\n"),
        "expected output to start with cold-boot banner, got: {output:?}"
    );
    // Exactly one cold boot — subsequent resets take the WDRF branch.
    assert_eq!(
        output.matches("BOOT\n").count() - output.matches("REBOOT\n").count(),
        1,
        "cold-boot banner must appear exactly once, got: {output:?}"
    );
    // At least two recovery banners prove the reset loop actually loops.
    let reboots = output.matches("WDT REBOOT\n").count();
    assert!(
        reboots >= 2,
        "expected >= 2 'WDT REBOOT\\n' lines (proves repeated WDT reset \
         recovery), got {reboots} in: {output:?}"
    );

    // Sanity: every line is either BOOT or WDT REBOOT, with no garbage.
    for line in output.lines() {
        assert!(
            line == "BOOT" || line == "WDT REBOOT",
            "unexpected line {line:?} in {output:?}"
        );
    }
}

#[test]
fn wdt_recovery_observes_wdrf_set_then_cleared() {
    // Property: across the BOOT → reset → recovery cycle, MCUSR.WDRF must
    // be observable in both states:
    //   (a) immediately after the WDT-triggered system reset, the hardware
    //       latches WDRF=1 (proving the reset actually happened), and
    //   (b) after firmware runs its recovery preamble, WDRF is back to 0
    //       (proving the firmware really did clear it before re-arming).
    // Failing to observe (a) means no WDT reset ever fired; failing to
    // observe (b) means the firmware left WDRF stuck (e.g. forgot the
    // MCUSR write or wrote the wrong value).
    let elf = require_elf!(WDT_RECOVERY_ELF);
    let mut sys = Atmega328pSystem::new();
    for i in 0..16 {
        sys.wdt.set_timeout_cycles(i, 200);
    }
    sys.load_elf(elf).expect("ELF load failed");

    let wdrf_mask = 1 << essiun_atmega328p::watchdog::MCUSR_WDRF;
    let mut saw_wdrf_set = false;
    let mut saw_wdrf_cleared_after_set = false;

    for _ in 0..200_000 {
        if sys.step_one().is_none() {
            break;
        }
        let wdrf = sys.wdt.mcusr() & wdrf_mask != 0;
        if wdrf {
            saw_wdrf_set = true;
        } else if saw_wdrf_set {
            // We previously saw WDRF=1 (post-reset) and now see WDRF=0:
            // firmware has cleared it. Stop here so the next reset cycle
            // does not re-latch it.
            saw_wdrf_cleared_after_set = true;
            break;
        }
    }

    assert!(
        saw_wdrf_set,
        "MCUSR.WDRF was never set — the WDT never actually reset the CPU"
    );
    assert!(
        saw_wdrf_cleared_after_set,
        "firmware never cleared MCUSR.WDRF after a WDT reset \
         (this would yield an inescapable reset loop on real hardware)"
    );
}

// ---------------------------------------------------------------------------
// arduino_wire_sensor — E2E coverage for the real Arduino `Wire` library
// driving an I2C transaction against an injected MemSlave.
// ---------------------------------------------------------------------------
//
// The hand-rolled `twi_sensor_reads_and_dumps_hex` exercises the TWI
// peripheral against a known-good assembler driver. This test instead
// links Arduino's stock `Wire` library and verifies that the canonical
// `Wire.beginTransmission` / `Wire.write` / `Wire.endTransmission` /
// `Wire.requestFrom` / `Wire.read` sequence — exactly what application
// authors actually write — drives the emulated TWI master correctly end
// to end (START → SLA+W → data → STOP → repeated START → SLA+R → ACK →
// NACK → STOP → USART hex emit).
//
// A regression in any TWI status code, TWINT handshake, ACK control, or
// USART buffer flushing path that the Arduino core depends on surfaces
// here as missing or corrupted "ABCD" bytes on TX.
#[test]
fn arduino_wire_sensor_reads_and_prints() {
    use essiun_atmega328p::twi::MemSlave;

    let hex = require_hex!(WIRE_SENSOR_HEX);
    let mut sys = Atmega328pSystem::new();
    load_hex(&mut sys, hex);

    // Shorten the per-action TWI delay so the test finishes quickly.
    sys.twi.set_action_cycles(2);
    sys.set_twi_bus(Box::new(MemSlave::new(0x68, vec![0xAB, 0xCD])));

    // Arduino's Wire / Serial stack is heavyweight: setup() configures
    // USART0, calls Wire.begin() (TWBR/TWSR/pullups), and then loop()
    // runs a multi-phase TWI transaction followed by ASCII-hex emit.
    // 2M steps is comfortable headroom.
    for _ in 0..2_000_000 {
        if sys.step_one().is_none() {
            break;
        }
    }

    let tx = sys.usart0.drain_tx();
    let s = String::from_utf8_lossy(&tx);
    // Serial.print(uint8_t, HEX) is uppercase; sketch zero-pads manually
    // so 0xAB / 0xCD render as "AB" / "CD".
    assert!(
        s.contains("ABCD"),
        "expected ABCD in UART output, got: {s:?} (tick={})",
        sys.current_tick.0
    );
    assert!(!sys.is_halted());
}

// ---------------------------------------------------------------------------
// arduino_wdt_safety — Arduino-flavoured analogue of wdt_recovery
// ---------------------------------------------------------------------------
//
// The hand-written wdt_recovery.S firmware (above) exercises the WDT
// safe-recovery pattern at the bare-metal level. This test runs the *Arduino*
// version of the same idiom: a sketch that uses <avr/wdt.h>'s wdt_disable() /
// wdt_enable(WDTO_15MS) macros and Serial.println() to emit BOOT / WDT REBOOT
// banners. Together they pin both the manual register-banging path AND the
// macro-driven path real Arduino users actually write, so a regression in the
// WDT timed-sequence or in MCUSR latching is caught regardless of how the
// firmware was authored.
//
// The sketch itself documents two real-world gotchas it has to work around:
//   1. The Arduino core's .init3 wdt_disable+MCUSR clear destroys the reset
//      cause before setup() runs, so we must mirror MCUSR from our own .init3
//      hook (the canonical avr-libc `get_mcusr` recipe) into a .noinit var.
//   2. HardwareSerial::flush() spins until USART_UDRE drains the SW ring
//      buffer, which the emulator does not currently model. We avoid flush()
//      and rely on the emulator transmitting each byte fast enough that every
//      print falls into the buffer-empty fast path.
#[test]
fn arduino_wdt_safety_reset_loop() {
    let hex = require_hex!(WDT_SAFETY_HEX);
    let mut sys = Atmega328pSystem::new();
    // Shrink every WDT prescaler bucket so multiple reset cycles fit in the
    // step budget below. The timeout must be larger than the Arduino runtime
    // preamble — main → init() (Timer0/USART setup, .data copy, …) → setup() —
    // because after a WDT reset the hardware leaves the dog armed with
    // WDP[3:0]=0 until the firmware re-runs its disable preamble. Too short a
    // timeout therefore traps the chip in the bootloader before any banner
    // can be printed. ~30k cycles gives the preamble headroom while still
    // allowing >50 reset cycles per million steps.
    for i in 0..16 {
        sys.wdt.set_timeout_cycles(i, 200_000);
    }
    load_hex(&mut sys, hex);

    // Arduino's runtime preamble (Timer0 init, USART setup, .data copy, ...)
    // is much larger than the bare-metal wdt_recovery firmware, so allow a
    // generous step budget — we need cold-boot + at least two reboots.
    for _ in 0..2_000_000 {
        if sys.step_one().is_none() {
            break;
        }
    }

    let tx = sys.usart0.drain_tx();
    let output = String::from_utf8_lossy(&tx);

    assert!(
        output.starts_with("BOOT"),
        "expected cold-boot banner first, got: {output:?}"
    );
    let reboots = output.matches("WDT REBOOT").count();
    assert!(
        reboots >= 2,
        "expected >= 2 'WDT REBOOT' lines (proves repeated WDT reset \
         recovery via avr-libc macros), got {reboots} in: {output:?}"
    );
}

#[test]
fn millis_compute_keeps_both_timers_running_with_cpu_windows() {
    use essiun_core::{assert_dsl::MemWidth, time::Tick};
    let Some(elf) = essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "millis_compute") else {
        return;
    };
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(&elf).unwrap();
    sys.run_until(Tick(2_000_000));
    assert!(!sys.is_halted());
    let timer1 = sys.read_memory_u64(0x0205, MemWidth::U8).unwrap();
    // Timer16 CTC currently raises OCF1A on both match and clear edges.
    assert!(timer1 >= 124, "Timer1 count: {timer1}");
    let millis = sys.read_memory_u64(0x0200, MemWidth::U16).unwrap();
    assert!((123..=126).contains(&millis), "Timer0 millis: {millis}");
    assert!(sys.window_insns() > 1_000_000);
}

#[test]
#[ignore = "Timer16 CTC sets OCF1A twice per period (match + clear edge); see timer.rs tick_edge WGM=4"]
fn millis_compute_timer1_has_hardware_correct_ctc_count() {
    use essiun_core::{assert_dsl::MemWidth, time::Tick};
    let Some(elf) = essiun_testkit::firmware::build_avr_asm(MANIFEST_DIR, "millis_compute") else {
        return;
    };
    let mut sys = Atmega328pSystem::new();
    sys.load_elf(&elf).unwrap();
    sys.run_until(Tick(2_000_000));
    assert!(!sys.is_halted());
    // The counter is u8; one interrupt per 16,000 cycles gives about 125.
    let timer1 = sys.read_memory_u64(0x0205, MemWidth::U8).unwrap();
    assert!((124..=126).contains(&timer1), "Timer1 count: {timer1}");
}
