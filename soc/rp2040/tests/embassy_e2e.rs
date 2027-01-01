//! Embassy firmware E2E on RP2040 with byte-exact UART output, wire-completion
//! timing, and deterministic replay across different `run_until` partitions.

use std::sync::OnceLock;
use std::time::Instant;

use mimop::time::Tick;
use mimop_rp2040::system::Rp2040System;
use mimop_testkit::firmware::{EmbassyElfs, build_embassy};

const HELLO: &[u8] = include_bytes!("firmware-embassy/expected/embassy_hello.uart");
const UART_IRQ: &[u8] = include_bytes!("firmware-embassy/expected/embassy_uart_irq.uart");
const RX_PUSH_TICK: u64 = 18_000_000;
const SYS_HZ: u64 = 125_000_000;

static FIRMWARE: OnceLock<Option<EmbassyElfs>> = OnceLock::new();

fn firmware() -> Option<&'static EmbassyElfs> {
    FIRMWARE
        .get_or_init(|| build_embassy(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}

#[derive(Debug, PartialEq, Eq)]
struct Replay {
    tick: u64,
    bytes: Vec<u8>,
    registers: mimop_rp2040::cpu::state::Registers,
    line_times: Vec<(Vec<u8>, u64, u64)>,
    gpio_high: bool,
    ibrd: u32,
    fbrd: u32,
    clk_peri_hz: u64,
}

fn advance(sys: &mut Rp2040System, target: u64, partitioned: bool) {
    if partitioned {
        let mut stride = 37_111u64;
        while sys.time().0 < target {
            let next = (sys.time().0 + stride).min(target);
            sys.run_until_time(Tick(next));
            assert!(!sys.is_halted(), "halt at {next}: {:?}", sys.halt_reason());
            stride = (stride * 7 / 5 + 13) % 97_001 + 11_003;
        }
    } else {
        sys.run_until_time(Tick(target));
        assert!(
            !sys.is_halted(),
            "halt at {target}: {:?}",
            sys.halt_reason()
        );
    }
    // One cycle of the ring oscillator takes up to 20 periods of 125 MHz.
    assert!((target..target + 20).contains(&sys.time().0));
}

fn drain(sys: &mut Rp2040System, bytes: &mut Vec<u8>, lines: &mut Vec<(Vec<u8>, u64, u64)>) {
    let start = bytes.len();
    bytes.extend(sys.periph.uart0.drain_tx());
    let us = (u64::from(sys.periph.timer.debug_read(sys.current_tick, 0x24)) << 32)
        | u64::from(sys.periph.timer.debug_read(sys.current_tick, 0x28));
    let mut line_start = bytes[..start]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1);
    for index in start..bytes.len() {
        if bytes[index] == b'\n' {
            lines.push((bytes[line_start..=index].to_vec(), sys.time().0, us));
            line_start = index + 1;
        }
    }
}

fn advance_watching_tx(
    sys: &mut Rp2040System,
    target: u64,
    partitioned: bool,
    bytes: &mut Vec<u8>,
    lines: &mut Vec<(Vec<u8>, u64, u64)>,
) {
    while sys.time().0 < target {
        let now = sys.time().0;
        let due = sys.periph.uart0.next_tx_due(now).unwrap_or(now + 125);
        let next = due.max(now + 1).min(target);
        advance(sys, next, partitioned);
        drain(sys, bytes, lines);
    }
}

fn replay(sys: &Rp2040System, bytes: Vec<u8>, lines: Vec<(Vec<u8>, u64, u64)>) -> Replay {
    Replay {
        tick: sys.time().0,
        bytes,
        registers: sys.core0.cpu.reg.clone(),
        line_times: lines,
        gpio_high: sys.resolved_gpio.is_output_high(25),
        ibrd: sys.periph.uart0.read(0x24),
        fbrd: sys.periph.uart0.read(0x28),
        clk_peri_hz: sys
            .periph
            .clocks
            .clk_peri_hz(
                &sys.periph.pll_sys,
                &sys.periph.pll_usb,
                &sys.periph.xosc,
                sys.time().0,
            )
            .expect("clk_peri must be active"),
    }
}

fn run_hello(elf: &[u8], partitioned: bool) -> Replay {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).expect("load embassy_hello ELF");
    let mut bytes = Vec::new();
    let mut lines = Vec::new();
    advance(&mut sys, 16_000_000, partitioned);
    for (index, target) in [
        16_375_000, 17_625_000, 18_875_000, 20_125_000, 21_375_000, 22_625_000, 23_500_000,
    ]
    .into_iter()
    .enumerate()
    {
        advance_watching_tx(&mut sys, target, partitioned, &mut bytes, &mut lines);
        assert_eq!(
            sys.resolved_gpio.is_output_high(25),
            index.min(5) % 2 == 1,
            "checkpoint {index} at tick {target}"
        );
    }
    replay(&sys, bytes, lines)
}

fn run_uart_irq(elf: &[u8], partitioned: bool) -> Replay {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).expect("load embassy_uart_irq ELF");
    let mut bytes = Vec::new();
    let mut lines = Vec::new();
    advance(&mut sys, 16_000_000, partitioned);
    advance_watching_tx(&mut sys, RX_PUSH_TICK, partitioned, &mut bytes, &mut lines);
    assert_eq!(
        bytes,
        &UART_IRQ[..UART_IRQ.iter().position(|&b| b == b'\n').unwrap() + 1]
    );
    for &byte in b"hello\n" {
        assert!(
            sys.push_uart_rx_paced(0, byte).is_accepted(),
            "UART RX rejected at tick {RX_PUSH_TICK}"
        );
    }
    advance_watching_tx(&mut sys, 19_000_000, partitioned, &mut bytes, &mut lines);
    replay(&sys, bytes, lines)
}

fn frame_ticks(r: &Replay) -> u64 {
    assert_eq!((r.ibrd, r.fbrd, r.clk_peri_hz), (67, 52, 125_000_000));
    // PL011 16x oversampling: ten serial bits per 8N1 frame.
    10 * (64 * u64::from(r.ibrd) + u64::from(r.fbrd)) * SYS_HZ / (4 * SYS_HZ)
}

#[test]
fn embassy_hello_e2e() {
    let Some(fw) = firmware() else { return };
    let start = Instant::now();
    let first = run_hello(&fw.hello, false);
    assert_eq!(first.bytes, HELLO);
    let frame = frame_ticks(&first);
    assert_eq!(frame, 10_850);
    for (i, (line, tick, us)) in first.line_times[..=5].iter().enumerate().skip(1) {
        assert!(line.starts_with(format!("tick {i} ").as_bytes()));
        let t = std::str::from_utf8(line)
            .unwrap()
            .split("t=")
            .nth(1)
            .unwrap()
            .split("ms")
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap();
        // The firmware rounds its time down to milliseconds.
        let lower = t * 1000 + (line.len() as u64 * frame).div_ceil(125);
        assert!(
            (*us >= lower && *us <= lower + 1_200),
            "tick {i} completed at tick {tick}, {us} us; bound {lower}..{}",
            lower + 1_200
        );
        eprintln!("tick {i}: {us} us, bound {lower}..{} us", lower + 1_200);
    }
    assert_eq!(first, run_hello(&fw.hello, true));
    eprintln!(
        "embassy_hello_e2e: {:.2}s; frame {frame} ticks",
        start.elapsed().as_secs_f64()
    );
}

#[test]
fn embassy_uart_irq_e2e() {
    let Some(fw) = firmware() else { return };
    let first = run_uart_irq(&fw.uart_irq, false);
    assert_eq!(first.bytes, UART_IRQ);
    assert_eq!(first.line_times.len(), 2);
    let frame = frame_ticks(&first);
    let echo = &first.line_times[1];
    let lower_tick = RX_PUSH_TICK + (6 + echo.0.len() as u64) * frame + 32 * (frame / 10);
    assert!(
        (lower_tick..=lower_tick + 25_000).contains(&echo.1),
        "echo completed at tick {}, bound {lower_tick}..{}",
        echo.1,
        lower_tick + 25_000
    );
    eprintln!(
        "echo: {} us, bound {}..{} us",
        echo.2,
        lower_tick / 125,
        (lower_tick + 25_000) / 125
    );
    assert_eq!(first, run_uart_irq(&fw.uart_irq, true));
}

#[test]
fn embassy_hello_step_one_reference_through_first_alarms() {
    let Some(fw) = firmware() else { return };
    let start = Instant::now();
    let make = || {
        let mut sys = Rp2040System::new();
        sys.load_elf(&fw.hello).unwrap();
        sys.run_until_time(Tick(16_000_000));
        sys.periph.uart0.drain_tx();
        sys
    };
    let mut reference = make();
    let mut candidate = make();
    let target = 17_625_000;
    while reference.time().0 < target {
        reference.step_one().expect("step_one halted");
    }
    candidate.run_until_time(Tick(target));
    assert_eq!(reference.current_tick, candidate.current_tick);
    assert_eq!(reference.core0.cpu.reg, candidate.core0.cpu.reg);
    assert_eq!(
        reference.core0.scs.nvic.vtor(),
        candidate.core0.scs.nvic.vtor()
    );
    assert_eq!(
        reference.periph.uart0.drain_tx(),
        candidate.periph.uart0.drain_tx()
    );
    assert_eq!(reference.resolved_gpio, candidate.resolved_gpio);
    eprintln!(
        "embassy step_one prefix through 7 ms and 10 ms alarms: {:.2}s",
        start.elapsed().as_secs_f64()
    );
}

#[cfg(feature = "profile")]
#[test]
fn embassy_hello_sleep_fast_forward() {
    let Some(fw) = firmware() else { return };
    let mut sys = Rp2040System::new();
    sys.load_elf(&fw.hello).unwrap();
    // XOSC startup occupies the first 16M ticks, so inspect 7.5M ticks after it.
    sys.run_until_time(Tick(16_000_000));
    let before_steps = sys.profile.cpu_steps;
    let before_batch = sys.batched_ticks();
    let before_poll = sys.poll_ff_ticks();
    sys.run_until_time(Tick(23_500_000));
    let steps = sys.profile.cpu_steps - before_steps;
    let batched = sys.batched_ticks() - before_batch;
    let poll = sys.poll_ff_ticks() - before_poll;
    let skipped = batched.saturating_sub(steps).saturating_sub(poll);
    eprintln!(
        "embassy post-startup CPU steps: {steps}/7500000 = {:.3}; batch ticks: {batched}/7500000 = {:.3}; poll fast-forward: {poll}; skipped sleep lower bound: {:.3}",
        steps as f64 / 7_500_000.0,
        batched as f64 / 7_500_000.0,
        skipped as f64 / 7_500_000.0
    );
    assert!(steps < 450_000, "CPU executed {steps} of 7.5M ticks");
    assert!(
        skipped > 6_500_000,
        "sleep was not skipped through the batch fast path: {batched} batch ticks, {steps} CPU steps"
    );
}
