use essiun_core::board::{BoardControl, BoardSystem};
use essiun_core::board_io::BoardInput;
use essiun_core::time::Tick;
use essiun_nucleo_g071rb::NucleoG071rbSystem;
use essiun_stm32g071::gpio::PortId;
use essiun_testkit::firmware::{G071HalElfs, build_g071_hal};
use essiun_testkit::firmware_pins::{KnownBuild, check};
use std::sync::OnceLock;

static FIRMWARE: OnceLock<Option<G071HalElfs>> = OnceLock::new();
fn firmware() -> Option<&'static G071HalElfs> {
    FIRMWARE
        .get_or_init(|| build_g071_hal(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}
fn board(elf: &[u8]) -> NucleoG071rbSystem {
    let mut board = NucleoG071rbSystem::new();
    board.load_elf(elf).unwrap();
    board
}
fn advance(board: &mut NucleoG071rbSystem, end: u64) {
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
    assert_eq!(tim.peek(essiun_stm32g071::tim::reg::ARR), 1599);
    assert_eq!(tim.peek(essiun_stm32g071::tim::reg::CCR1), 799);
    assert_eq!(tim.peek(essiun_stm32g071::tim::reg::CCR2), 399);
    pin(
        "g071 hal pwm",
        &fw.pwm,
        &[("arr", 1599), ("ccr1", 799), ("ccr2", 399)],
    );
}
