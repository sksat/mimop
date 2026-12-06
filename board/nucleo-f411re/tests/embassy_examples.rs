use std::sync::OnceLock;
use std::time::Instant;

use essiun_core::board::{BoardControl, BoardSystem};
use essiun_core::board_io::BoardInput;
use essiun_core::defmt_bridge::DefmtDecoder;
use essiun_core::rtt_poller::{RttPoller, RttScanRange};
use essiun_core::time::Tick;
use essiun_nucleo_f411re::NucleoF411reSystem;
use essiun_stm32f411::gpio::PortId;
use essiun_testkit::firmware::{F411EmbassyElfs, build_f411_embassy};

static FIRMWARE: OnceLock<Option<F411EmbassyElfs>> = OnceLock::new();
fn firmware() -> Option<&'static F411EmbassyElfs> {
    FIRMWARE
        .get_or_init(|| build_f411_embassy(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}

#[derive(Debug, PartialEq, Eq)]
struct Trace {
    snapshot: essiun_stm32f411::snapshot::Stm32f411Snapshot,
    edges: Vec<essiun_stm32f411::bus::PadEdge>,
    frames: Vec<essiun_stm32f411::usart::TxFrame>,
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
    let mut poller = RttPoller::with_config(essiun_core::rtt_poller::RttPollerConfig {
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
        board.run_until(Tick(target));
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
    let psc = u64::from(t.snapshot.tim[3].peek(essiun_stm32f411::tim::reg::PSC));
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
        .filter(|s| s.contains(" INFO high ") || s.contains(" INFO low "))
        .collect();
    assert!(states.len() >= 14);
    for pair in states.windows(2) {
        assert_ne!(
            pair[0].contains(" INFO high "),
            pair[1].contains(" INFO high ")
        );
        // The defmt timestamp uses 32,768 Hz ticks, rounded to microseconds.
        let us = uptime_us(pair[1]) - uptime_us(pair[0]);
        assert!((300_000..=300_200).contains(&us), "{us}");
        assert!((9831..=9836).contains(&(us * 32_768 / 1_000_000)));
    }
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
        Some(essiun_stm32f411::sleep::SleepKind::Wfe)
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
}

#[test]
fn embassy_usart() {
    let Some(fw) = firmware() else { return };
    let rx = [(500_000, b'A'), (550_000, b'B')];
    let t = check_replay(&fw.usart, 900_000, &[], &rx);
    let bytes: Vec<u8> = t.frames.iter().map(|f| f.data as u8).collect();
    assert_eq!(bytes, b"Hello Embassy World!\r\nAB");
    assert!(
        t.lines
            .iter()
            .any(|s| s.contains("wrote Hello, starting echo"))
    );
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
}
