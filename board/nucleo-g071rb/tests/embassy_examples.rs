use mimop::board::Board;
use mimop::board_io::BoardInput;
use mimop::defmt_bridge::DefmtDecoder;
use mimop::rtt_poller::RttPoller;
use mimop::time::Tick;
use mimop_nucleo_g071rb::NucleoG071rb;
use mimop_stm32g071::gpio::PortId;
use mimop_testkit::firmware::{G071EmbassyElfs, build_g071_embassy};
use mimop_testkit::firmware_pins::{KnownBuild, check};
use std::sync::OnceLock;

static FIRMWARE: OnceLock<Option<G071EmbassyElfs>> = OnceLock::new();
fn firmware() -> Option<&'static G071EmbassyElfs> {
    FIRMWARE
        .get_or_init(|| build_g071_embassy(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}

struct Trace {
    board: NucleoG071rb,
    lines: Vec<String>,
}
fn uptime_us(line: &str) -> u64 {
    let stamp = line.split_whitespace().next().unwrap();
    let (seconds, micros) = stamp.split_once('.').unwrap();
    seconds.parse::<u64>().unwrap() * 1_000_000 + micros.parse::<u64>().unwrap()
}
fn pin(name: &str, elf: &[u8], values: &[(&str, u64)]) {
    const TOOLCHAIN: &str = "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME";
    const KNOWN: &[KnownBuild<'_>] = &[
        KnownBuild {
            fingerprint: "35bd4c6161e4ca44",
            toolchain: TOOLCHAIN,
            values: &[("sample_us", 183)],
        },
        KnownBuild {
            fingerprint: "47fab2f3e05486c2",
            toolchain: TOOLCHAIN,
            values: &[("pressed_us", 6_164), ("released_us", 18_676)],
        },
        KnownBuild {
            fingerprint: "2b68f427fc429353",
            toolchain: TOOLCHAIN,
            values: &[("first_frame", 7_392), ("last_frame", 239_172)],
        },
        KnownBuild {
            fingerprint: "84b1e46280da4ad7",
            toolchain: TOOLCHAIN,
            values: &[("first_frame", 5_764)],
        },
        KnownBuild {
            fingerprint: "517220591aec09d0",
            toolchain: TOOLCHAIN,
            values: &[("capture_us", 2_166)],
        },
        KnownBuild {
            fingerprint: "ccf60892599b7a1f",
            toolchain: TOOLCHAIN,
            values: &[("first_frame", 6_049), ("echo_frame", 201_460)],
        },
        KnownBuild {
            fingerprint: "6d1038f53adfb4f1",
            toolchain: TOOLCHAIN,
            values: &[("decoded_us", 500_183)],
        },
    ];
    check(name, elf, KNOWN, values);
}

fn run(
    elf: &[u8],
    end: u64,
    button: &[(u64, bool)],
    rx: &[(u64, u8)],
    analog_mv: Option<f64>,
    rx_pin: Option<(PortId, usize)>,
) -> Trace {
    let mut board = NucleoG071rb::new();
    if let Some(mv) = analog_mv {
        board.set_adc_voltage(1, mv / 1000.0).unwrap();
    }
    board.load_elf(elf).unwrap();
    let range = board.rtt_capability().unwrap().scan_range;
    let mut poller = RttPoller::with_config(mimop::rtt_poller::RttPollerConfig {
        symbol_addr: None,
        sram_base: range.sram_base,
        sram_size: range.sram_size,
    });
    let mut decoder = DefmtDecoder::from_elf(elf).unwrap();
    let mut lines = Vec::new();
    let mut b = 0;
    let mut r = 0;
    while board.current_tick().0 < end {
        let now = board.current_tick().0;
        let target = end
            .min(now + 20_000)
            .min(button.get(b).map_or(end, |x| x.0))
            .min(rx.get(r).map_or(end, |x| x.0));
        board.run_until(Tick(target));
        assert!(
            !board.is_halted(),
            "halt at {target}: {:?}, dmamux={:?}",
            board.halt_reason(),
            board.snapshot().dmamux
        );
        if let Some((bytes, is_defmt)) = poller.poll(board.rtt_capability().unwrap().memory) {
            assert!(is_defmt);
            lines.extend(decoder.decode(&bytes));
        }
        if button.get(b).is_some_and(|x| x.0 == target) {
            board.set_button("B1", button[b].1).unwrap();
            b += 1;
        }
        if rx.get(r).is_some_and(|x| x.0 == target) {
            if let Some((port, pin)) = rx_pin {
                assert!(board.push_rx_on_pin(port, pin, rx[r].1.into()));
            } else {
                board.push_uart_rx(0, rx[r].1);
            }
            r += 1;
        }
    }
    Trace { board, lines }
}

#[test]
fn embassy_blinky_pb7_and_rtt() {
    let Some(fw) = firmware() else { return };
    let t = run(&fw.blinky, 11_000_000, &[], &[], None, None);
    assert!(
        t.lines.iter().any(|s| s.contains("Hello World!")),
        "{:?}",
        t.lines
    );
    assert!(t.lines.iter().any(|s| s.contains(" high")), "{:?}", t.lines);
    assert!(t.lines.iter().any(|s| s.contains(" low")), "{:?}", t.lines);
    assert!(t.board.gpio_output_state().output_enable & (1 << 23) != 0);
    let states: Vec<_> = t
        .lines
        .iter()
        .filter(|s| s.contains(" INFO high") || s.contains(" INFO low"))
        .collect();
    assert!(states.len() >= 2);
    assert!((300_000..=300_200).contains(&(uptime_us(states[1]) - uptime_us(states[0]))));
    const KNOWN: &[KnownBuild<'_>] = &[KnownBuild {
        fingerprint: "855c56ef4f328225",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[("uptime_0", 61), ("uptime_1", 300_170)],
    }];
    check(
        "g071 embassy blinky",
        &fw.blinky,
        KNOWN,
        &[
            ("uptime_0", uptime_us(states[0])),
            ("uptime_1", uptime_us(states[1])),
        ],
    );
}

#[test]
fn embassy_button_exti_logs_press_and_release() {
    let Some(fw) = firmware() else { return };
    let t = run(
        &fw.button_exti,
        500_000,
        &[(100_000, true), (300_000, false)],
        &[],
        None,
        None,
    );
    let pressed = t.lines.iter().position(|s| s.contains("Pressed!"));
    let released = t.lines.iter().position(|s| s.contains("Released!"));
    assert!(
        pressed.is_some() && released.is_some() && pressed < released,
        "{:?}",
        t.lines
    );
    pin(
        "g071 embassy button_exti",
        &fw.button_exti,
        &[
            ("pressed_us", uptime_us(&t.lines[pressed.unwrap()])),
            ("released_us", uptime_us(&t.lines[released.unwrap()])),
        ],
    );
}

#[test]
fn embassy_usart_hello_and_echo() {
    let Some(fw) = firmware() else { return };
    let mut t = run(&fw.usart, 300_000, &[], &[(200_000, b'A')], None, None);
    let frames = t.board.take_tx_on_pin(PortId::A, 2);
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"Hello Embassy World!\r\nA"
    );
    pin(
        "g071 embassy usart",
        &fw.usart,
        &[
            ("first_frame", frames[0].end.0),
            ("echo_frame", frames.last().unwrap().end.0),
        ],
    );
}

#[test]
fn embassy_usart_dma_uses_usart1_pb6() {
    let Some(fw) = firmware() else { return };
    let mut t = run(&fw.usart_dma, 200_000, &[], &[], None, None);
    let frames = t.board.take_tx_on_pin(PortId::B, 6);
    let bytes: Vec<u8> = frames.iter().map(|f| f.data as u8).collect();
    assert_eq!(bytes, b"Hello Embassy World!\r\n");
    assert!(
        t.lines.iter().any(|s| s.contains("wrote Hello")),
        "{:?}",
        t.lines
    );
    pin(
        "g071 embassy usart_dma",
        &fw.usart_dma,
        &[("first_frame", frames[0].end.0)],
    );
}

#[test]
fn embassy_usart_buffered_receives() {
    let Some(fw) = firmware() else { return };
    let mut t = run(
        &fw.usart_buffered,
        500_000,
        &[],
        &[
            (200_000, b'A'),
            (210_000, b'B'),
            (220_000, b'C'),
            (230_000, b'D'),
        ],
        None,
        Some((PortId::B, 7)),
    );
    let frames = t.board.take_tx_on_pin(PortId::B, 6);
    let bytes: Vec<u8> = frames.iter().map(|f| f.data as u8).collect();
    assert!(bytes.ends_with(b"ABCD"), "{bytes:?}");
    pin(
        "g071 embassy usart_buffered",
        &fw.usart_buffered,
        &[
            ("first_frame", frames[0].end.0),
            ("last_frame", frames.last().unwrap().end.0),
        ],
    );
}

#[test]
fn embassy_adc_reports_pa1_voltage() {
    let Some(fw) = firmware() else { return };
    let t = run(&fw.adc, 2_000_000, &[], &[], Some(1650.0), None);
    assert!(
        t.lines.iter().any(|s| s.contains("2048 - 1650 mV")),
        "{:?}; pc={:#x}; adc={:?}",
        t.lines,
        t.board.snapshot().cpu.pc,
        t.board.snapshot().adc
    );
    let sample = t
        .lines
        .iter()
        .find(|s| s.contains("2048 - 1650 mV"))
        .unwrap();
    pin(
        "g071 embassy adc",
        &fw.adc,
        &[("sample_us", uptime_us(sample))],
    );
}

#[test]
fn embassy_input_capture_starts_pwm() {
    let Some(fw) = firmware() else { return };
    let mut board = NucleoG071rb::new();
    board.load_elf(&fw.input_capture).unwrap();
    let range = board.rtt_capability().unwrap().scan_range;
    let mut poller = RttPoller::with_config(mimop::rtt_poller::RttPollerConfig {
        symbol_addr: None,
        sram_base: range.sram_base,
        sram_size: range.sram_size,
    });
    let mut decoder = DefmtDecoder::from_elf(&fw.input_capture).unwrap();
    let mut lines = Vec::new();
    let mut last = false;
    for tick in (100..=100_000).step_by(100) {
        board.run_until(Tick(tick));
        assert!(!board.is_halted(), "{:?}", board.halt_reason());
        let level = board.soc().bus().gpio[0].pad_levels() & (1 << 8) != 0;
        if level != last {
            board.drive_gpio(0, Some(level)).unwrap();
            last = level;
        }
        if let Some((bytes, _)) = poller.poll(board.rtt_capability().unwrap().memory) {
            lines.extend(decoder.decode(&bytes));
        }
    }
    assert!(board.soc().bus().tim[0].peek(mimop_stm32g071::tim::reg::CR1) & 1 != 0);
    assert!(lines.iter().any(|s| s.contains("1000")), "{lines:?}");
    let capture = lines.iter().find(|s| s.contains(" INFO 1000 ")).unwrap();
    pin(
        "g071 embassy input_capture",
        &fw.input_capture,
        &[("capture_us", uptime_us(capture))],
    );
}

#[test]
fn embassy_pwm_input_decodes_loopback() {
    let Some(fw) = firmware() else { return };
    let mut board = NucleoG071rb::new();
    board.load_elf(&fw.pwm_input).unwrap();
    let range = board.rtt_capability().unwrap().scan_range;
    let mut poller = RttPoller::with_config(mimop::rtt_poller::RttPollerConfig {
        symbol_addr: None,
        sram_base: range.sram_base,
        sram_size: range.sram_size,
    });
    let mut decoder = DefmtDecoder::from_elf(&fw.pwm_input).unwrap();
    let mut lines = Vec::new();
    let mut last = false;
    for tick in (100..=8_100_000).step_by(100) {
        board.run_until(Tick(tick));
        assert!(!board.is_halted(), "{:?}", board.halt_reason());
        let level = board.soc().bus().gpio[0].pad_levels() & (1 << 8) != 0;
        if level != last {
            board.drive_gpio(0, Some(level)).unwrap();
            last = level;
        }
        if let Some((bytes, _)) = poller.poll(board.rtt_capability().unwrap().memory) {
            lines.extend(decoder.decode(&bytes));
        }
    }
    assert!(
        lines.iter().any(|s| s.contains("period ticks: 1000")),
        "{lines:?}; tim2={:?}; pa0={:#x}",
        board.soc().bus().tim[1],
        board.soc().bus().gpio[0].pad_levels()
    );
    assert!(
        lines.iter().any(|s| s.contains("width ticks: 250")),
        "{lines:?}"
    );
    let decoded = lines
        .iter()
        .find(|s| s.contains("period ticks: 1000"))
        .unwrap();
    pin(
        "g071 embassy pwm_input",
        &fw.pwm_input,
        &[("decoded_us", uptime_us(decoded))],
    );
}

use mimop::board::BoardSignals as _;

// RM0444 §35.5. Slave echoes the previous frame.
#[test]
fn embassy_spi_slave_echo() {
    let Some(f) = firmware() else { return };
    let mut b = NucleoG071rb::new();
    b.load_elf(&f.spi_slave).unwrap();
    b.run_until(Tick(100_000));
    b.spi_transfer(mimop::board_io::SpiTransfer {
        bus: 1,
        hz: 10000,
        words: vec![0x58, 0],
    })
    .unwrap();
    b.run_until(Tick(300_000));
    assert!(!b.is_halted());
    assert_eq!(b.take_spi_result().unwrap().words, [Some(0x35), Some(0x58)]);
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
