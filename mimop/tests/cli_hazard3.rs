#[path = "../../soc/rp2350/tests/hazard3/firmware.rs"]
mod firmware;
use mimop_core::board::BoardSystem;
use mimop_pico2::{Pico2System, Tick};
use std::process::Command;
#[test]
fn pico2_uart_and_trace() {
    let Some(elf) = firmware::assemble(
        0x10000000,
        "li t0,0x40070000\nli a0,0x301\nsw a0,48(t0)\nli a0,72\nsw a0,0(t0)\nli a0,51\nsw a0,0(t0)",
    ) else {
        return;
    };
    let mut board = Pico2System::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(1000));
    assert_eq!(board.drain_uart_tx(0), b"H3");
    let dir = mimop_testkit::scratch::ScratchDir::new("pico2-hazard3");
    let path = dir.join("uart.elf");
    std::fs::write(&path, elf).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mimop"))
        .arg("run")
        .arg(path)
        .args(["--board", "pico2", "--steps", "32", "--trace-regs"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && err.contains("a0="), "{err}");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("H3"),
        "{out:?}"
    );
}

use mimop_core::board::BoardSignals as _;
