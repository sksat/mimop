use mimop_atmega328p::system::Atmega328pSystem;
use mimop_rp_pico2::rp2350::system::{CpuCore, Rp2350System};
use mimop_rp2040::system::Rp2040System;
use mimop_stm32g071::system::Stm32g071System;

use crate::run::{CircuitDeviceInfo, DeviceStateSnapshot, RunResult};

/// Print a trace line after each step (RP2040).
pub fn print_trace_line(sys: &Rp2040System, regs: bool) {
    if regs {
        eprint!(
            "[{:>8}] PC=0x{:08X}  ",
            sys.current_tick.0, sys.core0.cpu.pc
        );
        for (i, r) in sys.core0.cpu.r[..13].iter().enumerate() {
            eprint!("r{i}={r:08X} ");
        }
        eprintln!(
            "SP={:08X} LR={:08X}",
            sys.core0.cpu.sp_main, sys.core0.cpu.lr
        );
    } else {
        eprintln!("[{:>8}] PC=0x{:08X}", sys.current_tick.0, sys.core0.cpu.pc);
    }
}

/// Print the active RP2350 core's PC and optional registers.
pub fn print_rp2350_trace_line(sys: &Rp2350System, regs: bool) {
    let CpuCore::Arm(core) = &sys.core0 else {
        let snapshot = sys.cpu_registers();
        eprint!(
            "[{:>8}] PC=0x{:08X}",
            sys.current_tick().0,
            snapshot.pc_byte_addr()
        );
        if regs {
            for r in snapshot.iter_entries() {
                eprint!(" {}={:08X}", r.name, r.value.as_u64())
            }
        }
        eprintln!();
        return;
    };
    if regs {
        eprint!("[{:>8}] PC=0x{:08X}  ", sys.current_tick().0, core.pc());
        for (i, r) in core.reg.r[..13].iter().enumerate() {
            eprint!("r{i}={r:08X} ");
        }
        eprintln!("SP={:08X} LR={:08X}", core.reg.sp_main(), core.reg.lr());
    } else {
        eprintln!("[{:>8}] PC=0x{:08X}", sys.current_tick().0, core.pc());
    }
}

/// Print the STM32 core's PC and optional registers.
pub fn print_stm32_trace_line(tick: u64, pc: u32, r: &[u32], sp: u32, lr: u32, regs: bool) {
    eprint!("[{tick:>8}] PC=0x{pc:08X}");
    if regs {
        eprint!("  ");
        for (i, value) in r.iter().take(13).enumerate() {
            eprint!("r{i}={value:08X} ");
        }
        eprint!("SP={sp:08X} LR={lr:08X}");
    }
    eprintln!();
}

/// Print the STM32G071 core's PC and optional registers.
pub fn print_g071_trace_line(sys: &Stm32g071System, regs: bool) {
    let cpu = sys.cpu();
    if regs {
        eprint!("[{:>8}] PC=0x{:08X}  ", sys.current_tick().0, cpu.pc);
        for (i, r) in cpu.reg.r[..13].iter().enumerate() {
            eprint!("r{i}={r:08X} ");
        }
        eprintln!("SP={:08X} LR={:08X}", cpu.reg.sp_main, cpu.reg.lr);
    } else {
        eprintln!("[{:>8}] PC=0x{:08X}", sys.current_tick().0, cpu.pc);
    }
}

/// Print a trace line after each step (AVR/ATmega328P).
pub fn print_avr_trace_line(sys: &Atmega328pSystem, regs: bool) {
    if regs {
        eprint!(
            "[{:>8}] PC=0x{:04X}  ",
            sys.current_tick.0,
            sys.cpu.pc * 2 // word → byte address
        );
        for (i, r) in sys.cpu.r.iter().enumerate() {
            eprint!("r{i}={r:02X} ");
            if (i + 1) % 8 == 0 && i < 31 {
                eprint!(" ");
            }
        }
        eprintln!("SP={:04X} SREG={:08b}", sys.cpu.sp, sys.cpu.sreg);
    } else {
        eprintln!("[{:>8}] PC=0x{:04X}", sys.current_tick.0, sys.cpu.pc * 2);
    }
}

pub fn print_summary(result: &RunResult) {
    eprintln!("--- Final State ---");
    eprintln!("Tick: {}", result.final_tick.0);
    let regs = &result.registers;
    let entries = regs.iter_entries();
    for (i, entry) in entries.iter().enumerate() {
        eprint!("  {}={}", entry.name, entry.value);
        if (i + 1) % 4 == 0 {
            eprintln!();
        }
    }
    if !entries.len().is_multiple_of(4) {
        eprintln!();
    }
    eprintln!(
        "GPIO: out=0x{:08X}  oe=0x{:08X}",
        result.gpio_out, result.gpio_oe
    );
    eprintln!(
        "Halted: {}{}",
        result.halted,
        result
            .halt_reason
            .as_ref()
            .map(|r| format!(" ({})", r))
            .unwrap_or_default()
    );
    for (port, count) in result.uart_counts.iter().enumerate() {
        if *count > 0 {
            eprintln!("UART{port} TX: {count} bytes");
        }
    }
    if !result.circuit_devices.is_empty() {
        print_circuit_devices(&result.circuit_devices);
    }
}

/// Print the structured lockup report (cause, CFSR / HFSR, BFAR / MMFAR)
/// when the run ended in a core lockup.
pub fn print_lockup(result: &RunResult) {
    if let Some(lockup) = &result.lockup {
        eprintln!(
            "LOCKUP: core{} in {} (exception {})",
            lockup.core, lockup.active_name, lockup.active_exception
        );
        eprintln!("  cause: {} at pc=0x{:08X}", lockup.cause, lockup.pc);
        let mut regs = format!("  CFSR=0x{:08X} HFSR=0x{:08X}", lockup.cfsr, lockup.hfsr);
        if let Some(bfar) = lockup.bfar {
            regs.push_str(&format!(" BFAR=0x{bfar:08X}"));
        }
        if let Some(mmfar) = lockup.mmfar {
            regs.push_str(&format!(" MMFAR=0x{mmfar:08X}"));
        }
        eprintln!("{regs}");
    }
}

/// Print circuit device states.
pub fn print_circuit_devices(devices: &[CircuitDeviceInfo]) {
    eprintln!("Circuit devices:");
    for d in devices {
        let state_str = match &d.state {
            DeviceStateSnapshot::Led { on } => {
                if *on {
                    "on"
                } else {
                    "off"
                }
            }
            DeviceStateSnapshot::PushButton { pressed } => {
                if *pressed {
                    "pressed"
                } else {
                    "released"
                }
            }
        };
        eprintln!("  [{}] {}: {}", d.index, d.label, state_str);
    }
}
