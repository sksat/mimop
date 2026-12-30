use std::sync::OnceLock;
use std::time::Instant;

use mimop_core::board::{BoardControl, BoardSystem};
use mimop_core::board_io::BoardInput;
use mimop_core::defmt_bridge::DefmtDecoder;
use mimop_core::rtt_poller::{RttPoller, RttScanRange};
use mimop_core::time::Tick;
use mimop_nucleo_f411re::NucleoF411reSystem;
use mimop_stm32f411::gpio::PortId;
use mimop_testkit::firmware::{F411EmbassyElfs, build_f411_embassy};
use mimop_testkit::firmware_pins::{KnownBuild, check as check_pin};

const PIN_EMBASSY_USART_BUFFERED: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "4bd44447b7a12e18",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[
            ("uptime_1", 19042),
            ("uptime_2", 25115),
            ("sleep_ff_ticks", 692248),
        ],
    },
    KnownBuild {
        fingerprint: "2c8a5cfb475d96eb",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[
            ("uptime_1", 19042),
            ("uptime_2", 25115),
            ("sleep_ff_ticks", 692248),
        ],
    },
];
const PIN_EMBASSY_BUTTON_EXTI: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "8a3b81865c7a8289",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[
            ("uptime_2", 18707),
            ("uptime_3", 31188),
            ("sleep_ff_ticks", 694445),
        ],
    },
    KnownBuild {
        fingerprint: "41bf7d9195c1b575",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[
            ("uptime_2", 18707),
            ("uptime_3", 31188),
            ("sleep_ff_ticks", 694445),
        ],
    },
];
const PIN_EMBASSY_BLINKY: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "719516c2a8815265",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[
            ("edge_0", 1920),
            ("edge_1", 4801224),
            ("edge_2", 9599728),
            ("edge_3", 14398232),
            ("edge_4", 19196736),
            ("edge_5", 23995240),
            ("edge_6", 28793744),
            ("edge_7", 33592248),
            ("edge_8", 38390752),
            ("edge_9", 43189256),
            ("edge_10", 47987760),
            ("edge_11", 52786264),
            ("edge_12", 57584768),
            ("edge_13", 62383272),
            ("edge_14", 67181776),
            ("uptime_1", 61),
            ("uptime_2", 300109),
            ("uptime_3", 600189),
            ("uptime_4", 900268),
            ("uptime_5", 1200347),
            ("uptime_6", 1500427),
            ("uptime_7", 1800506),
            ("uptime_8", 2100585),
            ("uptime_9", 2400665),
            ("uptime_10", 2700744),
            ("uptime_11", 3000823),
            ("uptime_12", 3300903),
            ("uptime_13", 3600982),
            ("uptime_14", 3901062),
            ("uptime_15", 4201141),
            ("sleep_ff_ticks", 69976216),
        ],
    },
    KnownBuild {
        fingerprint: "99b18e2300e61dec",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[
            ("edge_0", 1920),
            ("edge_1", 4801224),
            ("edge_2", 9599728),
            ("edge_3", 14398232),
            ("edge_4", 19196736),
            ("edge_5", 23995240),
            ("edge_6", 28793744),
            ("edge_7", 33592248),
            ("edge_8", 38390752),
            ("edge_9", 43189256),
            ("edge_10", 47987760),
            ("edge_11", 52786264),
            ("edge_12", 57584768),
            ("edge_13", 62383272),
            ("edge_14", 67181776),
            ("uptime_1", 61),
            ("uptime_2", 300109),
            ("uptime_3", 600189),
            ("uptime_4", 900268),
            ("uptime_5", 1200347),
            ("uptime_6", 1500427),
            ("uptime_7", 1800506),
            ("uptime_8", 2100585),
            ("uptime_9", 2400665),
            ("uptime_10", 2700744),
            ("uptime_11", 3000823),
            ("uptime_12", 3300903),
            ("uptime_13", 3600982),
            ("uptime_14", 3901062),
            ("uptime_15", 4201141),
            ("sleep_ff_ticks", 69976216),
        ],
    },
];
const PIN_EMBASSY_USART: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "e81926029c055605",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[
            ("frame_0", 4830),
            ("frame_1", 6220),
            ("frame_2", 7610),
            ("frame_3", 9000),
            ("frame_4", 10390),
            ("frame_5", 11780),
            ("frame_6", 13170),
            ("frame_7", 14560),
            ("frame_8", 15950),
            ("frame_9", 17340),
            ("frame_10", 18730),
            ("frame_11", 20120),
            ("frame_12", 21510),
            ("frame_13", 22900),
            ("frame_14", 24290),
            ("frame_15", 25680),
            ("frame_16", 27070),
            ("frame_17", 28460),
            ("frame_18", 29850),
            ("frame_19", 31240),
            ("frame_20", 32630),
            ("frame_21", 34020),
            ("frame_22", 502850),
            ("frame_23", 552860),
            ("sleep_ff_ticks", 0),
        ],
    },
    KnownBuild {
        fingerprint: "445e4d6dbe6d11f1",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[
            ("frame_0", 4830),
            ("frame_1", 6220),
            ("frame_2", 7610),
            ("frame_3", 9000),
            ("frame_4", 10390),
            ("frame_5", 11780),
            ("frame_6", 13170),
            ("frame_7", 14560),
            ("frame_8", 15950),
            ("frame_9", 17340),
            ("frame_10", 18730),
            ("frame_11", 20120),
            ("frame_12", 21510),
            ("frame_13", 22900),
            ("frame_14", 24290),
            ("frame_15", 25680),
            ("frame_16", 27070),
            ("frame_17", 28460),
            ("frame_18", 29850),
            ("frame_19", 31240),
            ("frame_20", 32630),
            ("frame_21", 34020),
            ("frame_22", 502850),
            ("frame_23", 552860),
            ("sleep_ff_ticks", 0),
        ],
    },
];
const PIN_EMBASSY_USART_DMA: &[KnownBuild<'_>] = &[
    KnownBuild {
        fingerprint: "cf40699380c686c0",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), CI CARGO_HOME=/home/runner/.cargo",
        values: &[("first_frame", 5454), ("first_wrote_dma", 30221)],
    },
    KnownBuild {
        fingerprint: "482d6eff9258b639",
        toolchain: "rustc 1.90.0 (1159e78c4 2025-09-14), Arch Linux local CARGO_HOME",
        values: &[("first_frame", 5454), ("first_wrote_dma", 30221)],
    },
];

static FIRMWARE: OnceLock<Option<F411EmbassyElfs>> = OnceLock::new();
fn firmware() -> Option<&'static F411EmbassyElfs> {
    FIRMWARE
        .get_or_init(|| build_f411_embassy(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}

#[derive(Debug, PartialEq, Eq)]
struct Trace {
    snapshot: mimop_stm32f411::snapshot::Stm32f411Snapshot,
    edges: Vec<mimop_stm32f411::bus::PadEdge>,
    frames: Vec<mimop_stm32f411::usart::TxFrame>,
    lines: Vec<String>,
    sleep_ticks: u64,
}

fn replay(
    elf: &[u8],
    end: u64,
    partition: u64,
    events: &[(u64, bool)],
    rx: &[(u64, u8)],
    step_prefix: usize,
) -> Trace {
    let mut board = NucleoF411reSystem::new();
    board.load_elf(elf).unwrap();
    board.soc_mut().bus_mut().set_pad_edge_recording(true);
    for _ in 0..step_prefix {
        assert!(board.step_one());
    }
    let range = board.rtt_capability().unwrap().scan_range;
    assert_eq!(range, RttScanRange::stm32f411re());
    let mut poller = RttPoller::with_config(mimop_core::rtt_poller::RttPollerConfig {
        symbol_addr: None,
        sram_base: range.sram_base,
        sram_size: range.sram_size,
    });
    let mut decoder = DefmtDecoder::from_elf(elf).unwrap();
    let mut lines = Vec::new();
    let mut e = 0;
    let mut r = 0;
    let mut poll_tick = 100_000;
    let start = Instant::now();
    while board.current_tick().0 < end {
        let now = board.current_tick().0;
        let next_event = events.get(e).map_or(end, |x| x.0);
        let next_rx = rx.get(r).map_or(end, |x| x.0);
        let target = end
            .min(next_event)
            .min(next_rx)
            .min(poll_tick)
            .min(now.saturating_add(partition.max(1)));
        if partition == 0 {
            assert!(board.step_one(), "{:?}", board.halt_reason());
        } else {
            board.run_until(Tick(target));
        }
        assert!(
            !board.is_halted(),
            "halt at {}: {:?}",
            board.current_tick().0,
            board.halt_reason()
        );
        if target == next_event && e < events.len() {
            board.set_button("B1", events[e].1).unwrap();
            e += 1;
        }
        if target == next_rx && r < rx.len() {
            assert!(board.push_uart_rx_paced(0, rx[r].1).is_accepted());
            r += 1;
        }
        if target == poll_tick {
            if let Some((bytes, is_defmt)) = poller.poll(board.rtt_capability().unwrap().memory) {
                assert!(is_defmt);
                lines.extend(decoder.decode(&bytes));
            }
            poll_tick += 100_000;
        }
    }
    if let Some((bytes, is_defmt)) = poller.poll(board.rtt_capability().unwrap().memory) {
        assert!(is_defmt);
        lines.extend(decoder.decode(&bytes));
    }
    eprintln!(
        "embassy replay {end} ticks: {:.2}s",
        start.elapsed().as_secs_f64()
    );

    Trace {
        snapshot: board.snapshot(),
        edges: board.soc_mut().bus_mut().take_pad_edges(),
        frames: board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2),
        lines,
        sleep_ticks: board.soc().sleep_ff_ticks(),
    }
}

fn uptime_us(line: &str) -> u64 {
    let stamp = line.split_whitespace().next().unwrap();
    let (seconds, micros) = stamp.split_once('.').unwrap();
    seconds.parse::<u64>().unwrap() * 1_000_000 + micros.parse::<u64>().unwrap()
}

fn check_replay(elf: &[u8], end: u64, events: &[(u64, bool)], rx: &[(u64, u8)]) -> Trace {
    let baseline = replay(elf, end, u64::MAX, events, rx, 0);
    for (partition, prefix) in [(11_003, 50), (65_536, 0), (310_001, 0)] {
        assert_eq!(baseline, replay(elf, end, partition, events, rx, prefix));
    }
    baseline
}

fn pin(name: &str, elf: &[u8], trace: &Trace, known: &[KnownBuild<'_>]) {
    let mut values = Vec::new();
    for (i, edge) in trace
        .edges
        .iter()
        .enumerate()
        .filter(|(_, e)| e.port == PortId::A && e.pin == 5)
    {
        values.push((format!("edge_{i}"), edge.tick.0));
    }
    for (i, frame) in trace.frames.iter().enumerate() {
        values.push((format!("frame_{i}"), frame.end.0));
    }
    for (i, line) in trace.lines.iter().enumerate() {
        if [
            "Pressed!",
            "Released!",
            "Received:",
            " INFO high",
            " INFO low",
        ]
        .iter()
        .any(|part| line.contains(part))
        {
            values.push((format!("uptime_{i}"), uptime_us(line)));
        }
    }
    values.push(("sleep_ff_ticks".to_string(), trace.sleep_ticks));
    let observed = values
        .iter()
        .map(|(name, value)| (name.as_str(), *value))
        .collect::<Vec<_>>();
    check_pin(name, elf, known, &observed);
}

#[test]
fn embassy_blinky() {
    let Some(fw) = firmware() else { return };
    let t = check_replay(&fw.blinky, 70_000_000, &[], &[]);
    assert!(
        t.lines.iter().any(|s| s.contains("Hello World!")),
        "{:?}",
        t.lines
    );
    let led: Vec<_> = t
        .edges
        .iter()
        .filter(|e| e.port == PortId::A && e.pin == 5)
        .collect();
    assert!(led.len() >= 14, "{led:?}");
    let psc = u64::from(t.snapshot.tim[3].peek(mimop_stm32f411::tim::reg::PSC));
    assert_eq!(psc, 16_000_000 / 32_768 - 1);
    // The timer's PSC converts Embassy's ceiling-rounded 300 ms (9,831 ticks)
    // to HCLK ticks. Alarm IRQ, executor wake and GPIO store cost under 4,096.
    let expected = (psc + 1) * (300_u64 * 32_768).div_ceil(1000);
    for pair in led.windows(2) {
        assert_ne!(pair[0].level, pair[1].level);
        let delta = pair[1].tick.0 - pair[0].tick.0;
        assert!((expected..=expected + 4096).contains(&delta), "{delta}");
    }
    let states: Vec<_> = t
        .lines
        .iter()
        .filter(|s| s.contains(" INFO high") || s.contains(" INFO low"))
        .collect();
    assert!(states.len() >= 14);
    for pair in states.windows(2) {
        assert_ne!(
            pair[0].contains(" INFO high"),
            pair[1].contains(" INFO high")
        );
        // The defmt timestamp uses 32,768 Hz ticks, rounded to microseconds.
        let us = uptime_us(pair[1]) - uptime_us(pair[0]);
        assert!((300_000..=300_200).contains(&us), "{us}");
        assert!((9831..=9836).contains(&(us * 32_768 / 1_000_000)));
    }
    pin("embassy_blinky", &fw.blinky, &t, PIN_EMBASSY_BLINKY);
}

#[test]
fn embassy_button_exti() {
    let Some(fw) = firmware() else { return };
    let events = [(300_000, true), (500_000, false)];
    let t = check_replay(&fw.button_exti, 700_000, &events, &[]);
    assert!(
        t.lines.iter().any(|s| s.contains("Pressed!")),
        "{:?}",
        t.lines
    );
    assert!(
        t.lines.iter().any(|s| s.contains("Released!")),
        "{:?}",
        t.lines
    );
    assert!(t.sleep_ticks > 0);
    assert_eq!(
        t.snapshot.sleep,
        Some(mimop_stm32f411::sleep::SleepKind::Wfe)
    );
    let pressed = t.lines.iter().position(|s| s.contains("Pressed!")).unwrap();
    let released = t
        .lines
        .iter()
        .position(|s| s.contains("Released!"))
        .unwrap();
    assert!(pressed < released);
    for (line, edge) in [(pressed, 300_000), (released, 500_000)] {
        // The 488-HCLK prescaler makes RTT uptime run slightly fast; account
        // for that drift before bounding EXTI IRQ, WFE wake and formatting.
        let tick = uptime_us(&t.lines[line]) * 16;
        assert!(
            (edge - 2048..=edge + 4096).contains(&tick),
            "{tick} after {edge}"
        );
    }
    pin(
        "embassy_button_exti",
        &fw.button_exti,
        &t,
        PIN_EMBASSY_BUTTON_EXTI,
    );
}

#[test]
fn embassy_usart() {
    let Some(fw) = firmware() else { return };
    let rx = [(500_000, b'A'), (550_000, b'B')];
    let t = check_replay(&fw.usart, 900_000, &[], &rx);
    let bytes: Vec<u8> = t.frames.iter().map(|f| f.data as u8).collect();
    assert_eq!(bytes, b"Hello Embassy World!\r\nAB");
    let frame_ticks = 10 * u64::from(t.snapshot.usart[1].brr);
    for pair in t.frames[..22].windows(2) {
        assert_eq!(pair[1].end.0 - pair[0].end.0, frame_ticks);
    }
    assert!(
        t.lines
            .iter()
            .any(|s| s.contains("wrote Hello, starting echo"))
    );
    pin("embassy_usart", &fw.usart, &t, PIN_EMBASSY_USART);
}

#[test]
fn embassy_usart_buffered() {
    let Some(fw) = firmware() else { return };
    let rx = [
        (300_000, b'A'),
        (300_000, b'B'),
        (300_000, b'C'),
        (400_000, b'D'),
    ];
    let t = check_replay(&fw.usart_buffered, 700_000, &[], &rx);
    assert!(
        t.lines.iter().any(|s| s.contains("Received:")),
        "{:?}",
        t.lines
    );
    let received: Vec<u8> = t
        .lines
        .iter()
        .filter_map(|line| line.split("Received: [").nth(1))
        .flat_map(|tail| tail.split(']').next().unwrap().split(", "))
        .filter_map(|number| number.parse().ok())
        .collect();
    assert_eq!(received, b"ABCD");
    let received_lines = t
        .lines
        .iter()
        .filter(|line| line.contains("Received:"))
        .collect::<Vec<_>>();
    assert_eq!(received_lines.len(), 2);
    for (line, rx_tick) in received_lines.into_iter().zip([300_000, 400_000]) {
        assert!((rx_tick..=rx_tick + 16_000).contains(&(uptime_us(line) * 16)));
    }
    pin(
        "embassy_usart_buffered",
        &fw.usart_buffered,
        &t,
        PIN_EMBASSY_USART_BUFFERED,
    );
}

#[test]
fn embassy_usart_dma() {
    let Some(fw) = firmware() else { return };
    let t = check_replay(&fw.usart_dma, 200_000, &[], &[]);
    let bytes: Vec<u8> = t.frames.iter().map(|frame| frame.data as u8).collect();
    assert!(
        bytes.starts_with(b"Hello DMA World 0!\r\nHello DMA World 1!\r\nHello DMA World 2!\r\n"),
        "{bytes:?}"
    );
    let writes = t
        .lines
        .iter()
        .filter(|line| line.contains("wrote DMA"))
        .collect::<Vec<_>>();
    assert!(writes.len() >= 3, "{:?}", t.lines);
    let mut board = NucleoF411reSystem::new();
    board.load_elf(&fw.usart_dma).unwrap();
    let range = board.rtt_capability().unwrap().scan_range;
    let mut poller = RttPoller::with_config(mimop_core::rtt_poller::RttPollerConfig {
        symbol_addr: None,
        sram_base: range.sram_base,
        sram_size: range.sram_size,
    });
    let mut decoder = DefmtDecoder::from_elf(&fw.usart_dma).unwrap();
    let first_wrote_dma = loop {
        assert!(board.step_one(), "{:?}", board.halt_reason());
        if let Some((bytes, _)) = poller.poll(board.rtt_capability().unwrap().memory)
            && decoder
                .decode(&bytes)
                .iter()
                .any(|line| line.contains("wrote DMA"))
        {
            break board.current_tick().0;
        }
        assert!(board.current_tick().0 < 100_000);
    };
    check_pin(
        "embassy_usart_dma",
        &fw.usart_dma,
        PIN_EMBASSY_USART_DMA,
        &[
            ("first_frame", t.frames[0].end.0),
            ("first_wrote_dma", first_wrote_dma),
        ],
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release-only: full step_one run")]
fn embassy_usart_dma_full_step_one_equivalence() {
    let Some(fw) = firmware() else { return };
    let step = replay(&fw.usart_dma, 200_000, 0, &[], &[], 0);
    let fast = replay(&fw.usart_dma, 200_000, u64::MAX, &[], &[], 0);
    assert_eq!(step.snapshot, fast.snapshot);
    assert_eq!(step.edges, fast.edges);
    assert_eq!(step.frames, fast.frames);
    assert_eq!(step.lines, fast.lines);
    assert_eq!(step.sleep_ticks, 0);
    assert!(fast.sleep_ticks > 0);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release-only: full step_one run")]
fn embassy_blinky_full_step_one_equivalence() {
    let Some(fw) = firmware() else { return };
    let start = Instant::now();
    let step = replay(&fw.blinky, 25_000_000, 0, &[], &[], 0);
    let fast = replay(&fw.blinky, 25_000_000, u64::MAX, &[], &[], 0);
    assert_eq!(step.snapshot, fast.snapshot);
    assert_eq!(step.edges, fast.edges);
    assert_eq!(step.frames, fast.frames);
    assert_eq!(step.lines, fast.lines);
    // Check the path counter separately because step_one does not fast-forward WFE.
    assert_eq!(step.sleep_ticks, 0);
    assert!(fast.sleep_ticks > 0);
    eprintln!(
        "embassy blinky full step_one: {:.2}s",
        start.elapsed().as_secs_f64()
    );
}

fn ws2812_trace(
    elf: &[u8],
    stepped_prefix: usize,
) -> (
    Vec<mimop_stm32f411::bus::PadEdge>,
    mimop_stm32f411::snapshot::Stm32f411Snapshot,
) {
    let mut board = NucleoF411reSystem::new();
    board.load_elf(elf).unwrap();
    board.soc_mut().bus_mut().set_pad_edge_recording(true);
    for _ in 0..stepped_prefix {
        assert!(board.step_one(), "{:?}", board.halt_reason());
    }
    board.run_until(Tick(12_000_000));
    assert!(!board.is_halted(), "{:?}", board.halt_reason());
    let edges = board.soc_mut().bus_mut().take_pad_edges();
    (edges, board.snapshot())
}

#[test]
fn embassy_ws2812_pwm_encodes_grb_and_step_prefix_matches() {
    let Some(fw) = firmware() else { return };
    let (edges, snapshot) = ws2812_trace(&fw.ws2812_pwm, 0);
    let pin: Vec<_> = edges
        .iter()
        .filter(|e| e.port == PortId::B && e.pin == 4)
        .copied()
        .collect();
    let rising: Vec<_> = pin.iter().filter(|e| e.level).collect();
    let falling: Vec<_> = pin.iter().filter(|e| !e.level).collect();
    assert_eq!(rising.len(), 48);
    assert_eq!(falling.len(), 48);
    assert!(
        rising[..24]
            .windows(2)
            .all(|w| w[1].tick.0 - w[0].tick.0 == 20)
    );
    assert!(
        rising[24..]
            .windows(2)
            .all(|w| w[1].tick.0 - w[0].tick.0 == 20)
    );
    let widths: Vec<_> = pin
        .windows(2)
        .filter(|w| w[0].level && !w[1].level)
        .map(|w| w[1].tick.0 - w[0].tick.0)
        .collect();
    assert_eq!(&widths[..24], &[6; 24]);
    assert_eq!(
        &widths[24..48],
        &[
            6, 6, 6, 6, 6, 6, 12, 6, 6, 6, 6, 6, 6, 6, 12, 6, 6, 6, 6, 6, 6, 6, 12, 6,
        ]
    );
    let decode = |frame: &[u64]| -> [u8; 3] {
        frame
            .as_chunks::<8>()
            .0
            .iter()
            .map(|bits| {
                bits.iter().enumerate().fold(0, |byte, (i, width)| {
                    byte | u8::from(*width == 12) << (7 - i)
                })
            })
            .collect::<Vec<_>>()
            .try_into()
            .unwrap()
    };
    assert_eq!(decode(&widths[..24]), [0, 0, 0]);
    assert_eq!(decode(&widths[24..48]), [2, 2, 2]);
    let (_, stepped) = ws2812_trace(&fw.ws2812_pwm, 37);
    assert_eq!(snapshot, stepped);
}
