use mimop::{
    board::Board as BoardTrait,
    board_io::BoardInput,
    defmt_bridge::DefmtDecoder,
    rtt_poller::{RttPoller, RttPollerConfig},
    time::Tick,
};
use mimop_nucleo_h743zi2::NucleoH743zi2 as Board;
use mimop_stm32h743::{
    sleep::SleepKind,
    tim::{TimId, reg},
    usart::TxFrame,
};
use mimop_testkit::{
    firmware::{H743EmbassyElfs, build_h743_embassy},
    firmware_pins::{KnownBuild, check},
};
use std::sync::OnceLock;

const PIN_BLINKY: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "64dbcfb698102237",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[
            ("edge_0", 2209),
            ("edge_1", 642956),
            ("edge_2", 1283543),
            ("edge_3", 1924124),
            ("uptime_0", 0),
            ("uptime_1", 10009),
            ("uptime_2", 20019),
            ("uptime_3", 30029),
            ("sleep_ff_ticks", 1961303),
        ],
    },
    KnownBuild {
        fingerprint: "e471047cf62a4ca8",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[
            ("edge_0", 2209),
            ("edge_1", 642956),
            ("edge_2", 1283543),
            ("edge_3", 1924124),
            ("uptime_0", 0),
            ("uptime_1", 10009),
            ("uptime_2", 20019),
            ("uptime_3", 30029),
            ("sleep_ff_ticks", 1961303),
        ],
    },
];

const PIN_BLINKY480: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "db415be99a5ff52d",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[
            ("edge_0", 2553),
            ("edge_1", 4807259),
            ("edge_2", 9611806),
            ("edge_3", 14416347),
            ("uptime_0", 0),
            ("uptime_1", 10009),
            ("uptime_2", 20019),
            ("uptime_3", 30029),
            ("sleep_ff_ticks", 14453183),
        ],
    },
    KnownBuild {
        fingerprint: "359c9331db8beb02",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[
            ("edge_0", 2553),
            ("edge_1", 4807259),
            ("edge_2", 9611806),
            ("edge_3", 14416347),
            ("uptime_0", 0),
            ("uptime_1", 10009),
            ("uptime_2", 20019),
            ("uptime_3", 30029),
            ("sleep_ff_ticks", 14453183),
        ],
    },
];

const PIN_BUTTON_EXTI: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "f2451badf1f867f9",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[
            ("edge_0", 100267),
            ("edge_1", 300267),
            ("uptime_0", 1525),
            ("uptime_1", 4638),
            ("sleep_ff_ticks", 495051),
        ],
    },
    KnownBuild {
        fingerprint: "b8943adc073aa3cb",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[
            ("edge_0", 100267),
            ("edge_1", 300267),
            ("uptime_0", 1525),
            ("uptime_1", 4638),
            ("sleep_ff_ticks", 495051),
        ],
    },
];

const PIN_USART: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "5471d14b8dbf75f7",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[
            ("frame_0", 13172),
            ("frame_1", 18732),
            ("frame_2", 24292),
            ("frame_3", 29852),
            ("frame_4", 35412),
            ("frame_5", 40972),
            ("frame_6", 46532),
            ("frame_7", 111185),
            ("frame_8", 161191),
            ("uptime_0", 0),
            ("uptime_1", 1617),
            ("uptime_2", 2380),
            ("sleep_ff_ticks", 0),
        ],
    },
    KnownBuild {
        fingerprint: "6fc2c1a0ff5f4fb0",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[
            ("frame_0", 13172),
            ("frame_1", 18732),
            ("frame_2", 24292),
            ("frame_3", 29852),
            ("frame_4", 35412),
            ("frame_5", 40972),
            ("frame_6", 46532),
            ("frame_7", 111185),
            ("frame_8", 161191),
            ("uptime_0", 0),
            ("uptime_1", 1617),
            ("uptime_2", 2380),
            ("sleep_ff_ticks", 0),
        ],
    },
];

const PIN_USART_DMA: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "a6f75a70ecd1c873",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[
            ("frame_0", 14023),
            ("frame_1", 19583),
            ("frame_2", 25143),
            ("frame_3", 30703),
            ("frame_4", 36263),
            ("frame_5", 41823),
            ("frame_6", 47383),
            ("frame_7", 111873),
            ("frame_8", 161873),
            ("uptime_0", 0),
            ("uptime_1", 1617),
            ("uptime_2", 2410),
            ("sleep_ff_ticks", 188790),
        ],
    },
    KnownBuild {
        fingerprint: "3e620e098d1df719",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[
            ("frame_0", 14023),
            ("frame_1", 19583),
            ("frame_2", 25143),
            ("frame_3", 30703),
            ("frame_4", 36263),
            ("frame_5", 41823),
            ("frame_6", 47383),
            ("frame_7", 111873),
            ("frame_8", 161873),
            ("uptime_0", 0),
            ("uptime_1", 1617),
            ("uptime_2", 2410),
            ("sleep_ff_ticks", 188790),
        ],
    },
];

fn firmware() -> Option<&'static H743EmbassyElfs> {
    static FW: OnceLock<Option<H743EmbassyElfs>> = OnceLock::new();
    FW.get_or_init(|| build_h743_embassy(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}

fn boot(elf: &[u8]) -> Board {
    let mut b = Board::new();
    b.load_elf(elf).unwrap();
    b
}

fn run(b: &mut Board, end: u64) {
    b.run_until(Tick(end));
    assert!(!b.is_halted(), "{}", b.debug_summary());
}

fn edge(b: &mut Board, level: bool) -> u64 {
    assert_ne!(b.leds()[0], level);
    for _ in 0..40_000 {
        assert!(b.step_one(), "{}", b.debug_summary());
        if b.leds()[0] == level {
            return b.current_tick().0;
        }
    }
    panic!("missing LD1 transition {}", b.debug_summary())
}

fn defmt_bytes(b: &mut Board) -> Vec<u8> {
    let cap = b.rtt_capability().unwrap();
    let range = cap.scan_range;
    let mut poller = RttPoller::with_config(RttPollerConfig {
        symbol_addr: None,
        sram_base: range.sram_base,
        sram_size: range.sram_size,
    });
    let (bytes, defmt) = poller.poll(cap.memory).unwrap();
    assert!(defmt);
    bytes
}

fn verify(
    name: &str,
    elf: &[u8],
    b: &mut Board,
    messages: &[&str],
    edges: &[u64],
    known: &[KnownBuild<'_>],
    inputs: impl FnOnce(&mut Board),
) -> Vec<TxFrame> {
    let bytes = defmt_bytes(b);
    let mut replay = boot(elf);
    let end = b.current_tick().0;
    for _ in 0..50 {
        assert!(replay.step_one());
    }
    inputs(&mut replay);
    while replay.current_tick().0 < end {
        let next = (replay.current_tick().0 + 11_003).min(end);
        run(&mut replay, next);
    }
    assert_eq!(defmt_bytes(&mut replay), bytes);
    assert_eq!(b.snapshot(), replay.snapshot());
    let frames = b.take_vcp_tx();
    assert_eq!(frames, replay.take_vcp_tx());
    let lines = DefmtDecoder::from_elf(elf).unwrap().decode(&bytes);
    let mut values = Vec::new();
    for (i, &tick) in edges.iter().enumerate() {
        values.push((format!("edge_{i}"), tick));
    }
    for (i, frame) in frames.iter().enumerate() {
        values.push((format!("frame_{i}"), frame.end.0));
    }
    let mut actual = Vec::new();
    for line in &lines {
        let (stamp, msg) = line.split_once(" INFO ").unwrap();
        values.push((
            format!("uptime_{}", actual.len()),
            stamp.replace('.', "").parse().unwrap(),
        ));
        actual.push(msg.split_once(" /").map_or(msg, |(text, _)| text));
    }
    assert_eq!(actual, messages);
    let sleep = b.soc().sleep_ff_ticks();
    if name == "usart" {
        assert_eq!(sleep, 0);
    } else {
        assert_eq!(b.soc().sleep_kind(), Some(SleepKind::Wfe));
        assert!(sleep > b.current_tick().0 / 2);
    }
    values.push(("sleep_ff_ticks".into(), sleep));
    check(
        name,
        elf,
        known,
        &values
            .iter()
            .map(|(k, v)| (k.as_str(), *v))
            .collect::<Vec<_>>(),
    );
    frames
}

fn blink(name: &str, elf: &[u8], hz: u64, known: &[KnownBuild<'_>]) {
    let mut b = boot(elf);
    let mut ticks = vec![edge(&mut b, true)];
    assert_eq!(b.sys_clk_hz(), hz);
    if hz == 480_000_000 {
        assert_eq!(b.soc().bus().pwr().vos(), 0);
        assert_eq!(b.soc().bus().pwr().read(12).unwrap() & 3, 2);
        assert_eq!(b.soc().bus().rcc().read(0x28).unwrap() & 0x3f3, 0x22);
    }
    let div = if hz == 480_000_000 { 2 } else { 1 };
    // TIM2 uses an integer prescaler and Embassy rounds 10 ms up to 328 ticks.
    let psc = b.snapshot().tim[TimId::Tim2 as usize].peek(reg::PSC);
    assert_eq!(u64::from(psc) + 1, hz / div / 32_768);
    let period = (u64::from(psc) + 1) * div * 328;
    for level in [false, true, false] {
        let last = *ticks.last().unwrap();
        run(&mut b, last + period - 2000);
        let now = edge(&mut b, level);
        assert!((now - last).abs_diff(period) <= 4096);
        ticks.push(now);
    }
    let end = ticks[3] + 50000;
    run(&mut b, end);
    verify(
        name,
        elf,
        &mut b,
        &["high", "low", "high", "low"],
        &ticks,
        known,
        |replay| {
            for (i, &tick) in ticks.iter().enumerate() {
                run(replay, tick - 1);
                assert_eq!(replay.leds()[0], i % 2 == 1);
                run(replay, tick);
                assert_eq!(replay.leds()[0], i % 2 == 0);
            }
        },
    );
}

#[test]
fn blinky() {
    if let Some(f) = firmware() {
        blink("blinky", &f.blinky, 64_000_000, PIN_BLINKY);
    }
}

#[test]
fn blinky480() {
    if let Some(f) = firmware() {
        blink("blinky480", &f.blinky480, 480_000_000, PIN_BLINKY480);
    }
}

#[test]
fn button_exti() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.button_exti);
    let mut ticks = Vec::new();
    let presses = [(100000, true), (300000, false)];
    for (time, level) in presses {
        run(&mut b, time);
        b.set_button("B1", true).unwrap();
        let now = edge(&mut b, level);
        assert!(now - time < 4096);
        ticks.push(now);
        run(&mut b, time + 50000);
        b.set_button("B1", false).unwrap();
    }
    run(&mut b, 500000);
    assert!(!b.leds()[0]);
    verify(
        "button_exti",
        &f.button_exti,
        &mut b,
        &["Pressed!", "Pressed!"],
        &ticks,
        PIN_BUTTON_EXTI,
        |replay| {
            for ((time, level), &tick) in presses.into_iter().zip(&ticks) {
                run(replay, time);
                replay.set_button("B1", true).unwrap();
                run(replay, tick - 1);
                assert_ne!(replay.leds()[0], level);
                run(replay, tick);
                assert_eq!(replay.leds()[0], level);
                run(replay, time + 50000);
                replay.set_button("B1", false).unwrap();
            }
        },
    );
}

fn echo(name: &str, elf: &[u8], known: &[KnownBuild<'_>]) {
    let mut b = boot(elf);
    let inject = |b: &mut Board| {
        for (time, byte) in [(100_000, b'A'), (150_000, b'B')] {
            run(b, time);
            assert!(b.push_uart_rx_paced(0, byte).is_accepted());
        }
    };
    inject(&mut b);
    run(&mut b, 200_000);
    if name == "usart_dma" {
        let mux = b.snapshot().dmamux1;
        assert_eq!(mux.selected_request(0), Some(46));
        assert_eq!(mux.selected_request(1), Some(45));
    }
    let frames = verify(
        name,
        elf,
        &mut b,
        &["ready", "echo 65", "echo 66"],
        &[],
        known,
        inject,
    );
    assert_eq!(
        frames.iter().map(|f| f.data as u8).collect::<Vec<_>>(),
        b"hello\r\nAB"
    );
    // 64 MHz / 115200 rounds to BRR 556, with ten bits per frame.
    for pair in frames[..7].windows(2) {
        assert_eq!(pair[1].end.0 - pair[0].end.0, 5560);
    }
}

#[test]
fn usart() {
    if let Some(f) = firmware() {
        echo("usart", &f.usart, PIN_USART);
    }
}

#[test]
fn usart_dma() {
    if let Some(f) = firmware() {
        echo("usart_dma", &f.usart_dma, PIN_USART_DMA);
    }
}

#[test]
fn wfe_step_equivalence() {
    let Some(f) = firmware() else { return };
    for (elf, end) in [(&f.blinky, 700_000), (&f.usart_dma, 100_000)] {
        let mut step = boot(elf);
        let mut fast = boot(elf);
        for _ in 0..end {
            assert!(step.step_one(), "{}", step.debug_summary());
        }
        run(&mut fast, end);
        assert_eq!(step.snapshot(), fast.snapshot());
        assert_eq!(step.take_vcp_tx(), fast.take_vcp_tx());
        assert_eq!(defmt_bytes(&mut step), defmt_bytes(&mut fast));
        assert_eq!(step.soc().sleep_ff_ticks(), 0);
        assert!(fast.soc().sleep_ff_ticks() > 0);
    }
}

#[test]
fn adc() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.adc);
    b.set_adc_voltage(10, 0.825).unwrap();
    b.set_adc_voltage(11, 2.475).unwrap();
    use mimop::state::SaveState;
    let mut step = boot(&f.adc);
    step.set_adc_voltage(10, 0.825).unwrap();
    step.set_adc_voltage(11, 2.475).unwrap();
    for _ in 0..2_000_000 {
        assert!(step.step_one(), "{}", step.debug_summary());
    }
    run(&mut b, 700_000);
    let mut replay = Board::new();
    replay.restore_state(&b.save_state().unwrap()).unwrap();
    run(&mut b, 2_000_000);
    run(&mut replay, 2_000_000);
    assert_eq!(step.snapshot(), b.snapshot());
    assert_eq!(replay.snapshot(), b.snapshot());
    assert_eq!(step.take_vcp_tx(), replay.take_vcp_tx());
    let bytes: Vec<_> = b.take_vcp_tx().iter().map(|f| f.data as u8).collect();
    assert_eq!(
        bytes,
        [
            16384u16,
            49152,
            16384,
            49152,
            16384,
            49152,
            (620u32 * 65536 / 3300) as u16,
            (1216u32 * 65536 / 3300) as u16
        ]
        .map(u16::to_le_bytes)
        .concat(),
        "{}",
        b.debug_summary()
    );
}

#[test]
fn half_duplex() {
    let Some(f) = firmware() else { return };
    let mut b = Board::new();
    let s = b.soc_mut();
    s.load_elf(&f.half_duplex).unwrap();
    s.run_until(Tick(1_000_000));
    assert_eq!(s.halt_reason(), None);
    let id = mimop_stm32h743::usart::UsartId::Usart3;
    assert!(s.bus().usart(id).single_wire());
    assert_eq!(
        s.take_tx(id)
            .iter()
            .map(|f| f.data as u8)
            .collect::<Vec<_>>(),
        b"HH"
    );
}

// RM0433 §50.5. Slave echoes the previous frame.
#[test]
fn embassy_spi_slave_echo() {
    let Some(f) = firmware() else { return };
    let mut b = boot(&f.spi_slave);
    b.run_until(Tick(100_000));
    b.spi_transfer(mimop::board_io::SpiTransfer {
        bus: 4,
        hz: 10000,
        words: vec![0x58, 0],
    })
    .unwrap();
    b.run_until(Tick(300_000));
    assert!(!b.is_halted());
    assert_eq!(b.take_spi_result().unwrap().words, [Some(0x35), Some(0x58)]);
}
