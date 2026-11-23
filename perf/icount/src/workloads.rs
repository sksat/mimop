//! Firmware workloads and their emulated drivers. Each run warms up before
//! entering the symbol that bounds Callgrind collection.

use crate::fingerprint;
use essiun_atmega328p::system::Atmega328pSystem;
use essiun_core::time::Tick;
use essiun_rp2040::system::Rp2040System;
use essiun_rp2350::system::Rp2350System;
use essiun_testkit::firmware;
use std::path::Path;
use std::process::Command;

/// Warmup duration in emulated ticks for either driver.
pub const WARMUP: u64 = 200_000;
/// Default `run_until` duration in emulated ticks.
pub const MEASURED_TICKS: u64 = 2_000_000;
/// Default `step_one` duration in calls.
pub const STEP_CALLS: u64 = 500_000;
// DMA fixtures finish their transfer during warmup, then idle; none measures active DMA.
const SPECS: &[(&str, &str, &str, &str)] = &[
    // Fixed branch loop and batch dispatch.
    ("rp2040", "blink_simple", "run_until", "asm"),
    // GPIO toggle and peripheral access.
    ("rp2040", "blink_toggle", "run_until", "asm"),
    // Arithmetic decode and execution.
    ("rp2040", "arith_loop", "run_until", "c"),
    // Instruction cache misses and decode.
    ("rp2040", "decode_thrash", "run_until", "asm"),
    // Timer interrupt delivery.
    ("rp2040", "timer_irq", "run_until", "asm"),
    // Active PIO state machine and CPU polling.
    ("rp2040", "pio_blink", "run_until", "c"),
    // PIO waveform generation and FIFO feed.
    ("rp2040", "pio_ws2812", "run_until", "c"),
    // PIO UART transmit and FIFO polling.
    ("rp2040", "pio_uart_tx", "run_until", "c"),
    // Dual-core idle batch scheduling.
    ("rp2040", "dualcore_idle", "run_until", "asm"),
    // Dual-core shared-memory contention.
    ("rp2040", "dualcore_contention", "run_until", "asm"),
    // GPIO toggle through one-step dispatch.
    ("rp2040", "blink_toggle", "step_one", "asm"),
    // Arithmetic loop through one-step dispatch.
    ("rp2040", "arith_loop", "step_one", "c"),
    // RP2350 SIO GPIO and batch dispatch.
    ("rp2350", "blink_sio", "run_until", "m33_asm"),
    // RP2350 arithmetic decode and execution.
    ("rp2350", "arith_loop", "run_until", "m33_c"),
    // RP2350 active PIO state machine.
    ("rp2350", "pio_blink", "run_until", "m33_c"),
    // RP2350 PIO waveform and FIFO feed.
    ("rp2350", "pio_ws2812", "run_until", "m33_c"),
    // RP2350 PIO UART and FIFO polling.
    ("rp2350", "pio_uart_tx", "run_until", "m33_c"),
    // RP2350 dual-core idle batch scheduling.
    ("rp2350", "dualcore_idle", "run_until", "m33_asm"),
    // RP2350 SIO GPIO through one-step dispatch.
    ("rp2350", "blink_sio", "step_one", "m33_asm"),
    // RP2350 arithmetic through one-step dispatch.
    ("rp2350", "arith_loop", "step_one", "m33_c"),
    // AVR GPIO loop and batched execution.
    ("atmega328p", "blink", "run_until", "avr_asm"),
    // AVR Timer0 compare interrupt delivery.
    ("atmega328p", "timer0_irq", "run_until", "avr_asm"),
    // AVR Timer1 compare interrupt delivery.
    ("atmega328p", "timer1_irq", "run_until", "avr_asm"),
    // AVR GPIO through one-step dispatch.
    ("atmega328p", "blink", "step_one", "avr_asm"),
];
/// All workload IDs in gate order.
pub fn ids() -> Vec<String> {
    SPECS
        .iter()
        .map(|(soc, name, driver, _)| format!("{soc}/{name}/{driver}"))
        .collect()
}
/// Build every distinct firmware fixture.
pub fn build_all(out: &Path) -> Result<(), String> {
    let mut built = std::collections::BTreeSet::new();
    for &(soc, name, _, kind) in SPECS {
        if !built.insert((soc, name)) {
            continue;
        }
        let path = out.join(soc).join(format!("{name}.elf"));
        let manifest = env!("CARGO_MANIFEST_DIR");
        let elf = std::panic::catch_unwind(|| match kind {
            "asm" => firmware::build_asm(manifest, name),
            "c" => firmware::build_c(manifest, name),
            "m33_asm" => firmware::build_m33_asm(manifest, name),
            "m33_c" => firmware::build_m33_c(manifest, name),
            "avr_asm" => firmware::build_avr_asm(manifest, name),
            _ => unreachable!(),
        })
        .map_err(|panic| {
            let message = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied())
                .unwrap_or("firmware builder panicked");
            format!("{soc}/{name}: {message}")
        })?
        .ok_or_else(|| {
            format!(
                "missing toolchain for {soc}/{name}: {}",
                if soc == "atmega328p" {
                    "clang with AVR target and avr-ld"
                } else {
                    "arm-none-eabi assembler/linker/GCC"
                }
            )
        })?;
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(path, elf).map_err(|e| e.to_string())?;
    }
    let versions: Vec<String> = ["arm-none-eabi-gcc", "arm-none-eabi-as", "clang", "avr-ld"]
        .into_iter()
        .filter_map(|tool| {
            let output = Command::new(tool).arg("--version").output().ok()?;
            if !output.status.success() {
                return None;
            }
            String::from_utf8(output.stdout)
                .ok()?
                .lines()
                .next()
                .map(str::to_owned)
        })
        .collect();
    std::fs::write(out.join("toolchains.txt"), versions.join("\n") + "\n")
        .map_err(|e| e.to_string())?;
    Ok(())
}

enum System {
    Rp2040(Box<Rp2040System>),
    Rp2350(Box<Rp2350System>),
    Avr(Box<Atmega328pSystem>),
}
/// Emulator state passed through the measured call boundary.
pub struct WorkloadState {
    system: System,
    step_one: bool,
    amount: u64,
}
impl WorkloadState {
    fn tick(&self) -> u64 {
        match &self.system {
            System::Rp2040(s) => s.current_tick.0,
            System::Rp2350(s) => s.current_tick().0,
            System::Avr(s) => s.current_tick.0,
        }
    }
    fn halted(&self) -> bool {
        match &self.system {
            System::Rp2040(s) => s.is_halted(),
            System::Rp2350(s) => s.is_halted(),
            System::Avr(s) => s.is_halted(),
        }
    }
    fn run_slices(&mut self, amount: u64) {
        let end = self.tick().saturating_add(amount);
        while self.tick() < end && !self.halted() {
            let next = self
                .tick()
                .saturating_add(match &self.system {
                    System::Rp2040(_) => 125_000,
                    System::Rp2350(_) => 150_000,
                    System::Avr(_) => 16_000,
                })
                .min(end);
            match &mut self.system {
                System::Rp2040(s) => s.run_until(Tick(next)),
                System::Rp2350(s) => s.run_until(Tick(next)),
                System::Avr(s) => s.run_until(Tick(next)),
            }
        }
    }
    fn steps(&mut self, count: u64) {
        for _ in 0..count {
            if self.halted() {
                break;
            }
            match &mut self.system {
                System::Rp2040(s) => {
                    s.step_one();
                }
                System::Rp2350(s) => {
                    s.step_one();
                }
                System::Avr(s) => {
                    s.step_one();
                }
            }
        }
    }
    fn drive(&mut self, amount: u64) {
        if self.step_one {
            self.steps(amount);
        } else {
            self.run_slices(amount);
        }
    }
}
/// Drive the measured region; Callgrind toggles collection on this symbol.
#[inline(never)]
#[unsafe(no_mangle)]
pub extern "Rust" fn essiun_icount_measured(state: &mut WorkloadState) {
    let state = std::hint::black_box(state);
    state.drive(state.amount);
    std::hint::black_box(state.tick());
}
/// Warm up and run one workload; `amount` means ticks for `run_until`, calls for `step_one`.
pub fn run(id: &str, fw_dir: &Path, amount: u64, warmup: u64) -> Result<(u64, String), String> {
    let &(soc, name, driver, _) = SPECS
        .iter()
        .find(|&&(soc, name, driver, _)| format!("{soc}/{name}/{driver}") == id)
        .ok_or_else(|| format!("unknown workload: {id}"))?;
    let elf = std::fs::read(fw_dir.join(soc).join(format!("{name}.elf")))
        .map_err(|e| format!("{id}: {e}"))?;
    let fingerprint = fingerprint::loaded_elf(&elf).map_err(|e| format!("{id}: {e}"))?;
    let system = match soc {
        "rp2040" => {
            let mut s = Rp2040System::new();
            s.load_elf(&elf).map_err(|e| format!("{e:?}"))?;
            System::Rp2040(Box::new(s))
        }
        "rp2350" => {
            let mut s = Rp2350System::new();
            s.load_elf(&elf).map_err(|e| format!("{e:?}"))?;
            System::Rp2350(Box::new(s))
        }
        _ => {
            let mut s = Atmega328pSystem::new();
            s.load_elf(&elf).map_err(|e| format!("{e:?}"))?;
            System::Avr(Box::new(s))
        }
    };
    let mut state = WorkloadState {
        system,
        step_one: driver == "step_one",
        amount,
    };
    // Warmup is specified in elapsed ticks even for the step_one driver.
    if state.step_one {
        let end = state.tick().saturating_add(warmup);
        while state.tick() < end && !state.halted() {
            state.steps(1);
        }
    } else {
        state.run_slices(warmup);
    }
    if state.halted() {
        return Err(format!("{id}: halted during warmup"));
    }
    let start = state.tick();
    essiun_icount_measured(&mut state);
    let elapsed = state.tick() - start;
    if state.halted() {
        return Err(format!("{id}: halted during measurement"));
    }
    if elapsed == 0 {
        return Err(format!("{id}: no elapsed ticks"));
    }
    Ok((elapsed, fingerprint))
}
