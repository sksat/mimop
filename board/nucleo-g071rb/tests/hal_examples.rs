use mimop::board::Board;
use mimop::board_io::BoardInput;
use mimop::time::Tick;
use mimop_nucleo_g071rb::NucleoG071rb;
use mimop_stm32g071::gpio::PortId;
use mimop_testkit::firmware::{G071HalElfs, build_g071_hal};
use mimop_testkit::firmware_pins::{KnownBuild, check};
use std::sync::OnceLock;

static FIRMWARE: OnceLock<Option<G071HalElfs>> = OnceLock::new();
fn firmware() -> Option<&'static G071HalElfs> {
    FIRMWARE
        .get_or_init(|| build_g071_hal(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}
fn board(elf: &[u8]) -> NucleoG071rb {
    let mut board = NucleoG071rb::new();
    board.load_elf(elf).unwrap();
    board
}
fn advance(board: &mut NucleoG071rb, end: u64) {
    board.run_until(Tick(end));
    assert!(
        !board.is_halted(),
        "halt at {end}: {:?}",
        board.halt_reason()
    );
}
fn pin(name: &str, elf: &[u8], values: &[(&str, u64)]) {
    const KNOWN: &[KnownBuild<'_>] = &[
        KnownBuild {
            fingerprint: "502f697f6cb96158",
            toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), any CARGO_HOME",
            values: &[("edge_0", 5_000_200), ("edge_1", 9_000_200)],
        },
        KnownBuild {
            fingerprint: "9796d24a7dcc0e9c",
            toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
            values: &[("period", 8_000_000)],
        },
        KnownBuild {
            fingerprint: "b239c9d93ce3335e",
            toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
            values: &[("pressed_sample", 1_800_000)],
        },
        KnownBuild {
            fingerprint: "e853887158b6e6dd",
            toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
            values: &[("first_frame", 3_062), ("echo_frame", 109_892)],
        },
        KnownBuild {
            fingerprint: "ae7337bd2ea9d753",
            toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
            values: &[("arr", 1599), ("ccr1", 799), ("ccr2", 399)],
        },
        KnownBuild {
            fingerprint: "16fcb913288d1056",
            toolchain: "rustc 1.90.0, local CARGO_HOME",
            values: &[("pc", 0x0800_078e)],
        },
    ];
    check(name, elf, KNOWN, values);
}

#[test]
fn hal_blinky_edges() {
    let Some(fw) = firmware() else { return };
    let mut b = board(&fw.blinky);
    let mut edges = Vec::new();
    let mut prior = b.led_on();
    for tick in (100..=12_000_000u64).step_by(100) {
        advance(&mut b, tick);
        if b.led_on() != prior {
            edges.push(tick);
            prior = b.led_on();
        }
    }
    assert!(edges.len() >= 2, "{edges:?}");
    pin(
        "g071 hal blinky",
        &fw.blinky,
        &[("edge_0", edges[0]), ("edge_1", edges[1])],
    );
}

#[test]
fn hal_blinky_timer_period() {
    let Some(fw) = firmware() else { return };
    let mut b = board(&fw.blinky_timer);
    let first = b.led_on();
    advance(&mut b, 100_000);
    assert_ne!(b.led_on(), first);
    advance(&mut b, 8_100_000);
    assert_eq!(b.led_on(), first);
    advance(&mut b, 16_100_000);
    assert_ne!(b.led_on(), first);
    pin(
        "g071 hal blinky_timer",
        &fw.blinky_timer,
        &[("period", 8_000_000)],
    );
}

#[test]
fn hal_button_changes_blink_rate() {
    let Some(fw) = firmware() else { return };
    let mut b = board(&fw.button);
    b.set_button("B1", true).unwrap();
    advance(&mut b, 100_000);
    let first = b.led_on();
    advance(&mut b, 1_800_000);
    assert_ne!(b.led_on(), first);
    pin(
        "g071 hal button",
        &fw.button,
        &[("pressed_sample", 1_800_000)],
    );
}

#[test]
fn hal_uart_hello_and_echo() {
    let Some(fw) = firmware() else { return };
    let mut b = board(&fw.uart);
    advance(&mut b, 100_000);
    let hello = b.take_tx_on_pin(PortId::A, 2);
    assert_eq!(
        hello.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"Hello\r\n"
    );
    b.push_uart_rx(0, b'A');
    advance(&mut b, 200_000);
    let echo = b.take_tx_on_pin(PortId::A, 2);
    assert_eq!(
        echo.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"0: 65\r\n"
    );
    pin(
        "g071 hal uart",
        &fw.uart,
        &[
            ("first_frame", hello[0].end.0),
            ("echo_frame", echo.last().unwrap().end.0),
        ],
    );
}

#[test]
fn hal_pwm_registers_before_breakpoint() {
    let Some(fw) = firmware() else { return };
    let mut b = board(&fw.pwm);
    b.run_until(Tick(10_000));
    let tim = &b.soc().bus().tim[0];
    assert_eq!(tim.peek(mimop_stm32g071::tim::reg::ARR), 1599);
    assert_eq!(tim.peek(mimop_stm32g071::tim::reg::CCR1), 799);
    assert_eq!(tim.peek(mimop_stm32g071::tim::reg::CCR2), 399);
    pin(
        "g071 hal pwm",
        &fw.pwm,
        &[("arr", 1599), ("ccr1", 799), ("ccr2", 399)],
    );
}

#[test]
fn bus_i2c() {
    use mimop::state::SaveState;
    use mimop_stm32g071::i2c::{I2cComponent, I2cId::I2c1, bit::*, reg};
    let Some(f) = firmware() else { return };
    let mut b = board(&f.i2c);
    b.attach_i2c_component(I2c1, I2cComponent::register_file(0x3c));
    let mut saved = None;
    // The example reports each result with hprintln!. STM32 boards provide no
    // semihosting service, so stop at the first BKPT 0xAB, after the write.
    let at_semihosting = |b: &NucleoG071rb| {
        let pc = b.soc().cpu().pc;
        b.soc().peek(pc, 2) == Some(0xbeab)
    };
    while !b.is_halted() && !at_semihosting(&b) && b.current_tick().0 < 50_000 {
        b.step_one();
        let cr = b.soc().bus().peek(I2c1.base() + reg::CR2, 4).unwrap();
        if cr & CR2_START != 0 && saved.is_none() {
            assert_eq!(
                cr,
                CR2_AUTOEND | (1 << CR2_NBYTES_SHIFT) | CR2_START | (0x3c << 1)
            );
            saved = Some(b.save_state().unwrap());
        }
    }
    assert!(at_semihosting(&b), "{:?}", b.halt_reason());
    let pc = b.soc().cpu().pc;
    pin("i2c", &f.i2c, &[("pc", pc.into())]);
    // The HAL clears STOPF itself, so only the absence of a NACK is visible.
    let isr = b.soc().bus().peek(I2c1.base() + reg::ISR, 4).unwrap();
    assert_eq!(isr & ISR_NACKF, 0);
    assert!(matches!(
        b.i2c_port(I2c1).components()[0],
        I2cComponent::RegisterFile {
            pointer: 0,
            selecting: false,
            ..
        }
    ));
    let mut restored = NucleoG071rb::new();
    restored.restore_state(&saved.unwrap()).unwrap();
    restored.run_until(b.current_tick());
    assert_eq!(b.snapshot(), restored.snapshot());
    assert!(b.save_state().unwrap() == restored.save_state().unwrap());
}

// RM0444 §32.4, figure 291. The master ends the read with a NACK.
#[test]
fn i2c_slave_transmit() {
    let Some(f) = firmware() else { return };
    let mut b = NucleoG071rb::new();
    b.load_elf(&f.i2c_slave).unwrap();
    b.run_until(Tick(100_000));
    b.i2c_transfer(mimop::board_io::I2cTransfer {
        bus: 1,
        address: 0x28,
        hz: 10_000,
        write: vec![],
        read: 2,
        restart: false,
    })
    .unwrap();
    b.run_until(Tick(300_000));
    assert!(!b.is_halted());
    assert_eq!(b.take_i2c_result().unwrap().bytes, [0x35, 0x58]);
}

// RM0444 §33.5.6. The HAL echo loop reads RDR after an actual PA3 frame.
#[test]
fn hal_uart_pad() {
    use mimop::board_io::BoardSignals;
    let Some(fw) = firmware() else {
        return;
    };
    let mut b = board(&fw.uart);
    advance(&mut b, 100_000);
    b.take_tx_on_pin(PortId::A, 2);
    let line = b.uart_rx_line_config(0).unwrap();
    let period = line.bit_ticks_num / line.bit_ticks_den;
    b.drive_gpio(3, Some(true)).unwrap();
    for slot in 0..10 {
        advance(&mut b, 100_000 + (slot + 1) * period);
        b.drive_gpio(3, Some((0x282 >> slot) & 1 != 0)).unwrap();
    }
    advance(&mut b, 200_000);
    let echo = b.take_tx_on_pin(PortId::A, 2);
    assert_eq!(
        echo.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"0: 65\r\n"
    );
}

// RM0444 §§16.4, 18.4. PA5 follows the CPU, PA2 follows COMP2 in hardware.
#[test]
fn comparator_pad_and_dac_sweep() {
    use mimop::board_io::BoardSignals;
    if firmware().is_none() {
        return;
    }
    let elf = |name: &str| {
        std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/firmware-hal/target/thumbv6m-none-eabi/release")
                .join(name),
        )
        .unwrap()
    };
    let mut b = board(&elf("comp"));
    b.set_adc_voltage(0, 1.).unwrap();
    b.set_adc_voltage(1, 2.).unwrap();
    b.set_adc_voltage(3, 0.1).unwrap();
    advance(&mut b, 10000);
    assert_eq!(b.gpio_output_state().output & 36, 36);
    b.set_adc_voltage(1, 0.2).unwrap();
    b.set_adc_voltage(3, 1.5).unwrap();
    advance(&mut b, 12000);
    assert_eq!(b.gpio_output_state().output & 36, 0);
    let mut b = board(&elf("dac"));
    advance(&mut b, 250000);
    let mv = b.analog_output_millivolts(4).unwrap();
    advance(&mut b, 255000);
    assert_ne!(b.analog_output_millivolts(4), Some(mv));
    assert!(b.analog_output_millivolts(5).is_some());
}
