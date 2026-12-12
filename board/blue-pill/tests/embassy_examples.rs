mod common;

use essiun_blue_pill::BluePillSystem;
use essiun_core::{
    board::{BoardSystem, MmioPolicy},
    board_io::BoardInput,
    defmt_bridge::DefmtDecoder,
    rtt_poller::{RttPoller, RttPollerConfig},
    time::Tick,
};
use essiun_testkit::firmware::{F103EmbassyElfs, build_f103_embassy};
use std::sync::OnceLock;

fn firmware() -> Option<&'static F103EmbassyElfs> {
    static ELFS: OnceLock<Option<F103EmbassyElfs>> = OnceLock::new();
    ELFS.get_or_init(|| build_f103_embassy(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}

fn startup(elf: &[u8]) -> BluePillSystem {
    let mut b = BluePillSystem::new();
    b.load_elf(elf).unwrap();
    // Embassy unlocks the backup domain via DBP. No RTC or backup data is used.
    b.set_mmio_policy(MmioPolicy::Lenient).unwrap();
    b.run_until(Tick(1200));
    let warnings = b.lenient_mmio_warnings();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("0x40007000 in PWR"));
    b.set_mmio_policy(MmioPolicy::Strict).unwrap();
    b
}

fn replay(elf: &[u8], end: u64, events: &[(u64, u8, bool)]) -> (Vec<String>, Vec<(u64, bool)>) {
    let mut b = startup(elf);
    b.set_adc_voltage(9, 1.65).unwrap();
    b.soc_mut().bus_mut().set_pad_edge_recording(true);
    let range = b.rtt_capability().unwrap().scan_range;
    assert_eq!((range.sram_base, range.sram_size), (0x20000000, 20480));
    let mut poller = RttPoller::with_config(RttPollerConfig {
        symbol_addr: None,
        sram_base: range.sram_base,
        sram_size: range.sram_size,
    });
    let mut decoder = DefmtDecoder::from_elf(elf).unwrap();
    let mut lines = Vec::new();
    let mut events = events.iter().peekable();
    while b.current_tick().0 < end {
        let next = events.peek().map_or(end, |e| e.0);
        b.run_until(Tick(next.min(b.current_tick().0 + 100_000)));
        assert!(
            !b.is_halted(),
            "{} {:?}",
            b.current_tick().0,
            b.halt_reason()
        );
        if b.current_tick().0 == next
            && let Some(&(_, pin, level)) = events.next()
        {
            b.drive_gpio(pin, Some(level)).unwrap();
        }
        if let Some((bytes, is_defmt)) = poller.poll(b.rtt_capability().unwrap().memory) {
            assert!(is_defmt);
            lines.extend(decoder.decode(&bytes));
        }
    }
    let led = common::led_edges(&mut b);
    let tim4 = b.snapshot().tim[3];
    assert_eq!((tim4[10], tim4[11]), (243, 65535));
    (lines, led)
}

fn uptime(line: &str) -> u64 {
    let (s, us) = line
        .split_whitespace()
        .next()
        .unwrap()
        .split_once('.')
        .unwrap();
    s.parse::<u64>().unwrap() * 1000000 + us.parse::<u64>().unwrap()
}

#[test]
fn blinky() {
    let Some(f) = firmware() else { return };
    let elf = &f.blinky;
    let (lines, led) = replay(elf, 7_000_000, &[]);
    assert_eq!(led.len(), 3);
    assert_eq!(lines.len(), 4);
    for (i, level) in ["high", "low", "high"].iter().enumerate() {
        assert_eq!(led[i].1, i % 2 == 0);
        assert!(lines[i + 1].contains(&format!("INFO {level}")));
    }
    // 300 ms rounds up to 9831 timer ticks. RTT and the executor add latency.
    assert!(
        led.windows(2)
            .all(|w| (w[1].0 - w[0].0).abs_diff(9831 * 244) < 2000)
    );
    common::check_rust(
        "embassy_blinky",
        elf,
        "83048b54b0f5b09b",
        "643b2a9e8a208655",
        &[("low", 2402367), ("high", 4802107), ("uptime", 300231)],
        &[
            ("low", led[1].0),
            ("high", led[2].0),
            ("uptime", uptime(&lines[2])),
        ],
    );
}

#[test]
fn hello() {
    let Some(f) = firmware() else { return };
    let elf = &f.hello;
    let (lines, _) = replay(elf, 17_000_000, &[]);
    assert_eq!(lines.len(), 3);
    assert!(lines.iter().all(|l| l.contains("Hello World!")));
    assert!(
        lines
            .windows(2)
            .all(|w| (uptime(&w[1]) - uptime(&w[0])).abs_diff(1_000_000) < 500)
    );
    common::check_rust(
        "embassy_hello",
        elf,
        "dca29d2be3f83265",
        "09a1bdc247ff477e",
        &[("second", 1000122), ("third", 2000244)],
        &[("second", uptime(&lines[1])), ("third", uptime(&lines[2]))],
    );
}

#[test]
fn adc() {
    let Some(f) = firmware() else { return };
    let elf = &f.adc;
    let (lines, _) = replay(elf, 1_000_000, &[]);
    assert_eq!(lines.len(), 3);
    assert!(
        lines[1..]
            .iter()
            .all(|line| line.contains("2048 - 1650 mV"))
    );
    assert!((uptime(&lines[2]) - uptime(&lines[1])).abs_diff(100_000) < 500);
    common::check_rust(
        "embassy_adc",
        elf,
        "3dcb44d5e79655ad",
        "b2429cab2e5c6a39",
        &[("first", 366), ("second", 100646)],
        &[("first", uptime(&lines[1])), ("second", uptime(&lines[2]))],
    );
}

#[test]
fn input_capture() {
    let Some(f) = firmware() else { return };
    let elf = &f.input_capture;
    // Replay PC13 on PA2 at the recorded ticks. Host injection occurs at the
    // tick boundary, independently of how the capture IRQ delays the next log.
    let (_, edges) = replay(elf, 5_000_000, &[]);
    assert_eq!(edges.len(), 3);
    assert!(edges[0].1 && !edges[1].1 && edges[2].1);
    let events: Vec<_> = edges
        .into_iter()
        .map(|(tick, level)| (tick, 2, level))
        .collect();
    let (lines, _) = replay(elf, 5_000_000, &events);
    let captures: Vec<_> = lines
        .iter()
        .filter(|l| l.contains("new capture!"))
        .collect();
    assert_eq!(captures.len(), 2);
    let count = |line: &str| {
        line.split_once("new capture! ")
            .unwrap()
            .1
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<u16>()
            .unwrap()
    };
    let first = count(captures[0]);
    let second = count(captures[1]);
    // TIM2 at 1 MHz wraps several times between rising edges.
    assert_eq!(
        second.wrapping_sub(first),
        ((events[2].0 - events[0].0) / 8) as u16
    );
    common::check_rust(
        "embassy_input_capture",
        elf,
        "cae4897acda935f7",
        "9fe6d0ed4ebde191",
        &[
            ("ccr_1", 120),
            ("ccr_2", 10358),
            ("first", 427),
            ("second", 600769),
        ],
        &[
            ("ccr_1", first.into()),
            ("ccr_2", second.into()),
            ("first", uptime(captures[0])),
            ("second", uptime(captures[1])),
        ],
    );
}

#[test]
fn pwm_input_reports_unsupported_slave_mode() {
    let Some(f) = firmware() else { return };
    let elf = &f.pwm_input;
    let mut b = startup(elf);
    b.run_until(Tick(10000));
    assert!(
        b.halt_reason()
            .is_some_and(|s| s.starts_with("unsupported: TIM slave mode")),
        "{:?}",
        b.halt_reason()
    );
    common::check_rust(
        "embassy_pwm_input",
        elf,
        "e9e782bedf157427",
        "3c762f6caf70145a",
        &[("halt", 2263)],
        &[("halt", b.current_tick().0)],
    );
}
