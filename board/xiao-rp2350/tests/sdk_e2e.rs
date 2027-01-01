//! Stock pico-sdk 2.3.1 examples through the xiao-rp2350 board API.
use mimop::board::Board;
use mimop::board_io::BoardInput;
use mimop::time::Tick;
use mimop_testkit::firmware::{
    PICO_SDK_HELLO_SERIAL_LINE, PICO_SDK_HELLO_TIMER_PREFIX, SdkElfs, build_pico_sdk_rp2350,
};
use mimop_xiao_rp2350::XiaoRp2350;
use std::sync::OnceLock;

const TICKS_PER_US: u64 = 150;
const STARTUP_US: u64 = 282 * 256 / 12;
static FIRMWARE: OnceLock<Option<SdkElfs>> = OnceLock::new();
fn firmware() -> Option<&'static SdkElfs> {
    FIRMWARE
        .get_or_init(|| build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}

#[test]
fn sdk_hello_adc_uses_board_voltage_input() {
    let Some(fw) = firmware() else { return };
    let mut board = XiaoRp2350::new();
    board.load_elf(&fw.hello_adc).unwrap();
    board.set_adc_voltage(0, 1.650).unwrap();
    board.run_until(Tick(15_000_000));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    let output = String::from_utf8(board.drain_uart_tx(0)).unwrap();
    assert!(output.contains("ADC Example, measuring GPIO26"), "{output}");
    assert!(
        output.contains("Raw value: 0x7ff, voltage: 1.649194 V"),
        "{output}"
    );
}
fn advance(board: &mut XiaoRp2350, us: u64) {
    board.run_until(Tick(us * TICKS_PER_US));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
}

fn watch_lines(board: &mut XiaoRp2350, end_us: u64) -> (Vec<u8>, Vec<u64>) {
    let end = end_us * TICKS_PER_US;
    let mut bytes = Vec::new();
    let mut lines = Vec::new();
    while board.current_tick().0 < end {
        let now = board.current_tick().0;
        let next = board
            .soc()
            .periph
            .uart0
            .next_tx_due(now)
            .unwrap_or(now + 15_000);
        board.run_until(Tick(next.max(now + 1).min(end)));
        assert!(!board.is_halted(), "{:?}", board.halt_reason());
        for byte in board.drain_uart_tx(0) {
            bytes.push(byte);
            if byte == b'\n' {
                lines.push(board.current_tick().0);
            }
        }
    }
    (bytes, lines)
}

fn frame_ticks(board: &XiaoRp2350) -> u64 {
    let uart = &board.soc().periph.uart0;
    let (ibrd, fbrd) = (uart.read(0x24), uart.read(0x28));
    let peri = board
        .soc()
        .periph
        .sysctrl
        .clk_peri_hz(board.current_tick().0)
        .unwrap();
    assert_eq!(peri, 150_000_000);
    (10 * (64 * u64::from(ibrd) + u64::from(fbrd)) * 150_000_000).div_ceil(4 * peri)
}

#[test]
fn sdk_hello_serial() {
    let Some(fw) = firmware() else { return };
    let mut board = XiaoRp2350::new();
    board.load_elf(&fw.hello_serial).unwrap();
    let (bytes, times) = watch_lines(&mut board, 2_100_000);
    assert_eq!(bytes, PICO_SDK_HELLO_SERIAL_LINE.repeat(3));
    assert_eq!(times.len(), 3);
    // SDK stdio flush waits for UARTFR.BUSY before starting the next sleep.
    let line_ticks = 15 * frame_ticks(&board);
    for (i, &tick) in times.iter().enumerate() {
        let expected =
            (STARTUP_US + i as u64 * 1_000_000) * TICKS_PER_US + (i as u64 + 1) * line_ticks;
        assert!(
            (expected..=expected + 7_500).contains(&tick),
            "line {i} at {tick}"
        );
    }
}

#[test]
fn sdk_blink_gpio25() {
    let Some(fw) = firmware() else { return };
    let mut board = XiaoRp2350::new();
    board.load_elf(&fw.blink).unwrap();
    for i in 0..6 {
        advance(&mut board, STARTUP_US + 125_000 + i * 250_000);
        assert_eq!(
            board.gpio_output_state().output & (1 << 25) != 0,
            i % 2 == 0,
            "half period {i}"
        );
        assert_ne!(board.gpio_output_state().output_enable & (1 << 25), 0);
    }
}

#[test]
fn sdk_hello_timer() {
    let Some(fw) = firmware() else { return };
    let mut board = XiaoRp2350::new();
    board.load_elf(&fw.hello_timer).unwrap();
    let (bytes, times) = watch_lines(&mut board, 400_000);
    assert_eq!(bytes, PICO_SDK_HELLO_TIMER_PREFIX);
    assert_eq!(times.len(), 1);
    let expected = STARTUP_US * TICKS_PER_US + 14 * frame_ticks(&board);
    assert!((expected..=expected + 7_500).contains(&times[0]));
    let timer = &board.soc().periph.timer0;
    let tick = board.soc().current_tick;
    // The startup code runs TICKS from the slower ring oscillator for a few microseconds.
    assert_eq!(timer.debug_read(tick, 0x28), 399_999);
    assert_eq!(timer.debug_read(tick, 0x20), 1 << 3);
    assert_eq!(timer.debug_read(tick, 0x3c), 0);
    assert_eq!(timer.debug_read(tick, 0x40) & (1 << 3), 1 << 3);
    let alarm_us = u64::from(timer.debug_read(tick, 0x1c));
    assert!(alarm_us.abs_diff(times[0] / TICKS_PER_US + 2_000_000) < 150);
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "the example busy-spins 2 s of virtual time; run in release"
)]
fn sdk_hello_timer_full() {
    let Some(fw) = firmware() else { return };
    let mut board = XiaoRp2350::new();
    board.load_elf(&fw.hello_timer).unwrap();
    board.run_until(Tick(12_100_000 * TICKS_PER_US));
    assert!(board.is_halted(), "{:?}", board.halt_reason());
    // Flush the final UART FIFO bytes after the SDK stops at _exit.
    board.soc_mut().periph.uart0.write(0x30, 0);
    let bytes = board.drain_uart_tx(0);
    let text = String::from_utf8(bytes).unwrap();
    let lines: Vec<_> = text.split_terminator("\r\n").collect();
    assert_eq!(lines.len(), 16, "{text:?}");
    assert_eq!(lines[0], "Hello Timer!");
    assert_eq!(lines[1], "Timer 983041 fired!");
    assert_eq!(lines[7], "cancelled... 1");
    assert_eq!(lines[14], "cancelled... 1");
    assert_eq!(lines[15], "Done");
    let repeat = |line: &str| -> u64 { line.strip_prefix("Repeat at ").unwrap().parse().unwrap() };
    let positive: Vec<_> = lines[2..7].iter().map(|line| repeat(line)).collect();
    let negative: Vec<_> = lines[8..14].iter().map(|line| repeat(line)).collect();
    assert!(
        positive[0].abs_diff(STARTUP_US + 2_500_000 + 35 * frame_ticks(&board) / TICKS_PER_US)
            < 150
    );
    for pair in positive.windows(2) {
        assert!((501_600..501_850).contains(&(pair[1] - pair[0])));
    }
    assert!(
        negative[0].abs_diff(STARTUP_US + 7_500_000 + 51 * frame_ticks(&board) / TICKS_PER_US)
            < 3_000
    );
    for pair in negative.windows(2) {
        assert_eq!(pair[1] - pair[0], 500_000);
    }
    let elapsed_us = board.current_tick().0 / TICKS_PER_US;
    assert!(
        elapsed_us.abs_diff(STARTUP_US + 12_000_000 + 73 * frame_ticks(&board) / TICKS_PER_US)
            < 5_000
    );
}

use mimop::board::BoardSignals as _;
