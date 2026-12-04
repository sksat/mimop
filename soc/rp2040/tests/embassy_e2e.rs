//! embassy-rp firmware E2E on the RP2040 Pico.
//!
//! The firmware (tests/firmware-embassy, pinned embassy versions, its own
//! Cargo workspace) is built here so the ELFs always match the sources. UART
//! output is compared byte-exactly with tests/firmware-embassy/expected/, line
//! completion is bounded in TIMER microseconds rather than instruction ticks
//! so instruction-cost changes do not break it, and each run is replayed with
//! a different run_until partition to check determinism.

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Instant;

use essiun_core::time::Tick;
use essiun_rp2040::system::Rp2040System;

const HELLO: &[u8] = include_bytes!("firmware-embassy/expected/embassy_hello.uart");
const UART_IRQ: &[u8] = include_bytes!("firmware-embassy/expected/embassy_uart_irq.uart");
const RX_PUSH_TICK: u64 = 2_000_000;

static FIRMWARE: OnceLock<Option<(Vec<u8>, Vec<u8>)>> = OnceLock::new();

fn firmware() -> Option<&'static (Vec<u8>, Vec<u8>)> {
    FIRMWARE
        .get_or_init(|| {
            let libdir = Command::new("rustc")
                .args(["--print", "target-libdir", "--target", "thumbv6m-none-eabi"])
                .output()
                .expect("failed to query rustc target libdir");
            assert!(
                libdir.status.success(),
                "rustc target query failed: {libdir:?}"
            );
            let path = PathBuf::from(
                String::from_utf8(libdir.stdout)
                    .expect("non-UTF-8 libdir")
                    .trim(),
            );
            // rustc may print a target libdir before rust-std is installed; libcore is the usable-target check.
            let installed = path
                .read_dir()
                .ok()
                .map(|entries| {
                    entries.filter_map(Result::ok).any(|entry| {
                        entry.file_name().to_string_lossy().starts_with("libcore-")
                            && entry.path().extension().is_some_and(|ext| ext == "rlib")
                    })
                })
                .unwrap_or(false);
            if !installed {
                eprintln!("skipping embassy E2E: thumbv6m-none-eabi rust-std is not installed");
                return None;
            }

            let fw_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/firmware-embassy");
            let output = Command::new("cargo")
                .args(["build", "--release", "--bins", "-j", "4", "--target-dir"])
                .arg(fw_dir.join("target"))
                .current_dir(&fw_dir)
                .env_remove("CARGO_TARGET_DIR")
                .env("CARGO_BUILD_RUSTC_WRAPPER", "")
                .env("RUSTC_WRAPPER", "")
                .output()
                .expect("failed to start embassy firmware build");
            assert!(
                output.status.success(),
                "embassy firmware build failed:\n{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let elf_dir = fw_dir.join("target/thumbv6m-none-eabi/release");
            Some((
                std::fs::read(elf_dir.join("embassy_hello")).expect("missing embassy_hello ELF"),
                std::fs::read(elf_dir.join("embassy_uart_irq"))
                    .expect("missing embassy_uart_irq ELF"),
            ))
        })
        .as_ref()
}

#[derive(Debug, PartialEq, Eq)]
struct Replay {
    tick: u64,
    bytes: Vec<u8>,
    registers: essiun_rp2040::cpu::state::Registers,
    line_times_us: Vec<(Vec<u8>, u64)>,
}

fn advance(sys: &mut Rp2040System, target: u64, partitioned: bool) {
    if partitioned {
        let mut stride = 37_111u64;
        while sys.current_tick.0 < target {
            let next = (sys.current_tick.0 + stride).min(target);
            sys.run_until(Tick(next));
            assert!(!sys.is_halted(), "halt at {next}: {:?}", sys.halt_reason());
            stride = (stride * 7 / 5 + 13) % 97_001 + 11_003;
        }
    } else {
        sys.run_until(Tick(target));
        assert!(
            !sys.is_halted(),
            "halt at {target}: {:?}",
            sys.halt_reason()
        );
    }
    assert_eq!(sys.current_tick.0, target);
}

fn drain(sys: &mut Rp2040System, bytes: &mut Vec<u8>, lines: &mut Vec<(Vec<u8>, u64)>) {
    let start = bytes.len();
    bytes.extend(sys.periph.uart0.drain_tx());
    let us = (u64::from(sys.periph.timer.debug_read(sys.current_tick, 0x24)) << 32)
        | u64::from(sys.periph.timer.debug_read(sys.current_tick, 0x28));
    let mut line_start = bytes[..start]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |index| index + 1);
    for index in start..bytes.len() {
        if bytes[index] == b'\n' {
            lines.push((bytes[line_start..=index].to_vec(), us));
            line_start = index + 1;
        }
    }
}

fn run_hello(elf: &[u8], partitioned: bool) -> Replay {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).expect("load embassy_hello ELF");
    let mut bytes = Vec::new();
    let mut lines = Vec::new();
    for (index, target) in [
        375_000, 1_625_000, 2_875_000, 4_125_000, 5_375_000, 6_625_000, 7_500_000,
    ]
    .into_iter()
    .enumerate()
    {
        advance(&mut sys, target, partitioned);
        drain(&mut sys, &mut bytes, &mut lines);
        assert_eq!(
            sys.resolved_gpio.is_output_high(25),
            index.min(5) % 2 == 1,
            "checkpoint {index} at tick {target}"
        );
    }
    Replay {
        tick: sys.current_tick.0,
        bytes,
        registers: sys.core0.cpu.reg.clone(),
        line_times_us: lines,
    }
}

fn run_uart_irq(elf: &[u8], partitioned: bool) -> Replay {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).expect("load embassy_uart_irq ELF");
    let mut bytes = Vec::new();
    let mut lines = Vec::new();
    advance(&mut sys, RX_PUSH_TICK, partitioned);
    drain(&mut sys, &mut bytes, &mut lines);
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
    advance(&mut sys, 3_000_000, partitioned);
    drain(&mut sys, &mut bytes, &mut lines);
    Replay {
        tick: sys.current_tick.0,
        bytes,
        registers: sys.core0.cpu.reg.clone(),
        line_times_us: lines,
    }
}

#[test]
fn embassy_hello_e2e() {
    let Some((elf, _)) = firmware() else { return };
    let start = Instant::now();
    let first = run_hello(elf, false);
    assert_eq!(first.bytes, HELLO);
    for i in 1..=5 {
        let (line, us) = &first.line_times_us[i];
        assert!(line.starts_with(format!("tick {i} ").as_bytes()));
        assert!(
            (10_000 * i as u64..10_000 * i as u64 + 15_000).contains(us),
            "tick {i} completed at {us} us"
        );
    }
    assert_eq!(first, run_hello(elf, true));
    eprintln!("embassy_hello_e2e: {:.2}s", start.elapsed().as_secs_f64());
}

#[test]
fn embassy_uart_irq_e2e() {
    let Some((_, elf)) = firmware() else { return };
    let start = Instant::now();
    let first = run_uart_irq(elf, false);
    assert_eq!(first.bytes, UART_IRQ);
    assert_eq!(first.line_times_us.len(), 2);
    let echo_us = first.line_times_us[1].1;
    assert!(
        (RX_PUSH_TICK / 125..24_001).contains(&echo_us),
        "echo completed at {echo_us} us"
    );
    assert_eq!(first, run_uart_irq(elf, true));
    eprintln!(
        "embassy_uart_irq_e2e: {:.2}s",
        start.elapsed().as_secs_f64()
    );
}
