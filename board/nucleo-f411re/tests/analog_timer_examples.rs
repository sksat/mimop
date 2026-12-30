use std::sync::OnceLock;
use std::time::Instant;

use mimop_core::board::BoardSystem;
use mimop_core::board_io::BoardInput;
use mimop_core::defmt_bridge::DefmtDecoder;
use mimop_core::rtt_poller::{RttPoller, RttPollerConfig};
use mimop_core::time::Tick;
use mimop_nucleo_f411re::NucleoF411reSystem;
use mimop_stm32f411::gpio::PortId;
use mimop_testkit::firmware::{
    F411EmbassyElfs, build_f411_embassy, build_f411_hal_rtic1, build_f411_hal_rtic2,
};

static RTIC2: OnceLock<Option<Vec<u8>>> = OnceLock::new();
static RTIC1: OnceLock<Option<Vec<u8>>> = OnceLock::new();
static EMBASSY: OnceLock<Option<F411EmbassyElfs>> = OnceLock::new();

fn logs(
    elf: &[u8],
    end: u64,
    wire: Option<(PortId, u8, u8)>,
    analog: Option<(u8, f64)>,
) -> (Vec<String>, Vec<mimop_stm32f411::bus::PadEdge>) {
    let started = Instant::now();
    let wire_edges = if let Some((port, pin, _)) = wire {
        logs(elf, end, None, analog)
            .1
            .into_iter()
            .filter(|e| e.port == port && e.pin == pin)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let mut next_wire = 0;
    let mut board = NucleoF411reSystem::new();
    board.load_elf(elf).unwrap();
    if let Some((ch, volts)) = analog {
        board.set_adc_voltage(ch, volts).unwrap();
    }
    board.soc_mut().bus_mut().set_pad_edge_recording(true);
    let range = board.rtt_capability().unwrap().scan_range;
    let mut poller = RttPoller::with_config(RttPollerConfig {
        symbol_addr: None,
        sram_base: range.sram_base,
        sram_size: range.sram_size,
    });
    let mut decoder = DefmtDecoder::from_elf(elf).unwrap();
    let mut lines = Vec::new();
    let mut edges = Vec::new();
    while board.current_tick().0 < end {
        let now = board.current_tick().0;
        let target = if wire.is_some() {
            wire_edges.get(next_wire).map_or(end, |e| e.tick.0)
        } else {
            (now + 1_000_000).min(end)
        };
        assert!(
            target > now,
            "wire replay stalled at {now}, next {next_wire}: {:?}",
            wire_edges.get(next_wire)
        );
        board.run_until(Tick(target));
        assert!(
            !board.is_halted(),
            "halt at {}: {:?}",
            board.current_tick().0,
            board.halt_reason()
        );
        if let Some((_, _, host_pin)) = wire
            && next_wire < wire_edges.len()
            && target == wire_edges[next_wire].tick.0
        {
            assert_eq!(board.current_tick().0, wire_edges[next_wire].tick.0);
            board
                .drive_gpio(host_pin, Some(wire_edges[next_wire].level))
                .unwrap();
            next_wire += 1;
        }
        let batch = board.soc_mut().bus_mut().take_pad_edges();
        edges.extend(batch);
        if let Some((bytes, is_defmt)) = poller.poll(board.rtt_capability().unwrap().memory) {
            assert!(is_defmt);
            let decoded = decoder.decode(&bytes);
            lines.extend(decoded);
        }
    }
    eprintln!(
        "analog/timer example {end} ticks: {:.2}s",
        started.elapsed().as_secs_f64()
    );
    if wire == Some((PortId::A, 5, 0)) {
        let actual: Vec<_> = edges
            .iter()
            .filter(|e| e.port == PortId::A && e.pin == 5)
            .copied()
            .collect();
        assert_eq!(
            actual, wire_edges,
            "PA5 wire replay must follow actual output edges"
        );
    }
    (lines, if wire.is_some() { wire_edges } else { edges })
}

#[test]
fn hal_rtic2_pwm_wire_yields_three_exact_tim5_captures() {
    let Some(elf) = RTIC2.get_or_init(|| build_f411_hal_rtic2(env!("CARGO_MANIFEST_DIR"))) else {
        return;
    };
    let (lines, edges) = logs(elf, 300_000, Some((PortId::A, 5, 0)), None);
    let periods: Vec<_> = edges
        .iter()
        .filter(|e| e.port == PortId::A && e.pin == 5 && e.level)
        .collect();
    assert!(periods.len() >= 4, "PA5 rising edges: {periods:?}");
    for pair in periods.windows(2).take(3) {
        assert_eq!(pair[1].tick.0 - pair[0].tick.0, 48_000_000 / 893);
    }
    let frequencies: Vec<f32> = lines
        .iter()
        .filter_map(|line| line.split("Freq: ").nth(1))
        .map(|value| value.split_whitespace().next().unwrap().parse().unwrap())
        .collect();
    assert!(frequencies.len() >= 4, "RTT: {lines:?}");
    let expected = 48_000_000_f32 / (48_000_000 / 893) as f32;
    for &frequency in frequencies.iter().skip(1).take(3) {
        assert_eq!(frequency, expected);
    }
}

#[test]
fn hal_rtic1_adc_dma_reports_calibrated_pb1_and_temperature_twice() {
    let Some(elf) = RTIC1.get_or_init(|| build_f411_hal_rtic1(env!("CARGO_MANIFEST_DIR"))) else {
        return;
    };
    let (lines, _) = logs(elf, 170_000_000, None, Some((9, 1.650)));
    let readings: Vec<_> = lines
        .iter()
        .filter_map(|line| line.split("temperature: ").nth(1))
        .collect();
    assert!(readings.len() >= 2, "RTT: {lines:?}");
    for reading in readings.iter().take(2) {
        let (temp, voltage) = reading.split_once(", voltage: ").unwrap();
        let temp: f32 = temp.parse().unwrap();
        let voltage: u16 = voltage.split_whitespace().next().unwrap().parse().unwrap();
        let raw = (1650_u32 * 4095 + 1650) / 3300;
        assert_eq!(voltage, (raw * 3300 / 4095) as u16);
        // RM0383 §11.10 puts F411 temperature on IN18; stm32f4xx-hal
        // src/adc/f4.rs:208 maps Temperature to unconnected IN16.
        let expected = 80.0 * (0.0 - 959.0) / (1207.0 - 959.0) + 30.0;
        assert!((temp - expected).abs() < 0.02, "{temp} vs {expected}");
    }
}

#[test]
fn embassy_adc_reports_pc1_vref_and_temperature() {
    let Some(fw) = EMBASSY.get_or_init(|| build_f411_embassy(env!("CARGO_MANIFEST_DIR"))) else {
        return;
    };
    let (lines, _) = logs(&fw.adc, 9_000_000, None, Some((11, 1.650)));
    assert!(
        lines.iter().any(|s| s.contains("PC1: 2048 (1649 mV)")),
        "{lines:?}"
    );
    assert!(
        lines.iter().any(|s| s.contains("VrefInt: 1502")),
        "{lines:?}"
    );
    // RM0383 §11.10 and stm32f4xx-hal src/adc/f4.rs:208 disagree on F411;
    // embassy-stm32 0.6.0 also reads unconnected IN16 for Temperature.
    assert!(
        lines
            .iter()
            .any(|s| s.contains("Internal temp: 0 (-279.0 C)")),
        "{lines:?}"
    );
}

#[test]
fn embassy_pwm_cycles_four_duties_at_300_ms() {
    let Some(fw) = EMBASSY.get_or_init(|| build_f411_embassy(env!("CARGO_MANIFEST_DIR"))) else {
        return;
    };
    let (lines, edges) = logs(&fw.pwm, 20_000_000, None, None);
    assert!(
        lines.iter().any(|s| s.contains("PWM initialized")),
        "{lines:?}"
    );
    let pa8: Vec<_> = edges
        .iter()
        .filter(|e| e.port == PortId::A && e.pin == 8)
        .collect();
    let rising: Vec<_> = pa8.iter().filter(|e| e.level).collect();
    assert!(rising.len() > 1000, "PA8 edges: {}", pa8.len());
    for pair in rising
        .windows(2)
        .filter(|w| w[0].tick.0 > 5_000_000)
        .take(100)
    {
        assert_eq!(pair[1].tick.0 - pair[0].tick.0, 1_600);
    }
    for (start, expected_fraction) in [(5_000_000, 1_u64), (10_000_000, 2), (15_000_000, 4)] {
        let pulse = pa8
            .windows(2)
            .find(|w| w[0].level && !w[1].level && w[0].tick.0 > start)
            .unwrap();
        let width = pulse[1].tick.0 - pulse[0].tick.0;
        let expected = if expected_fraction == 4 {
            1_599
        } else {
            1_600 * expected_fraction / 4
        };
        assert_eq!(width, expected, "pulse after {start}");
    }
    assert!(!pa8.iter().any(|e| e.tick.0 < 4_800_000 && e.level));
}

#[test]
fn embassy_input_capture_replays_pb2_trace_on_pb10() {
    let Some(fw) = EMBASSY.get_or_init(|| build_f411_embassy(env!("CARGO_MANIFEST_DIR"))) else {
        return;
    };
    let (lines, edges) = logs(
        &fw.input_capture,
        30_000_000,
        Some((PortId::B, 2, 26)),
        None,
    );
    let captures: Vec<u32> = lines
        .iter()
        .filter_map(|line| line.split("new capture! ").nth(1))
        .map(|value| value.split_whitespace().next().unwrap().parse().unwrap())
        .collect();
    assert!(
        captures.len() >= 2,
        "captures={captures:?}, lines={lines:?}"
    );
    let rising: Vec<_> = edges
        .iter()
        .filter(|e| e.port == PortId::B && e.pin == 2 && e.level)
        .collect();
    // Where the edges fall within the timer's 16-tick period depends on the
    // firmware build, but one phase has to explain every capture.
    let counts = |phase| {
        captures.iter().zip(&rising).all(|(capture, edge)| {
            u64::from(capture - captures[0]) == (edge.tick.0 - rising[0].tick.0 + phase) / 16
        })
    };
    assert!((0..16).any(counts), "captures={captures:?}");
    assert!(edges.iter().any(|e| e.port == PortId::B && e.pin == 2));
}
