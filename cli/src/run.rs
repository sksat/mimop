use std::path::PathBuf;

use clap::Args;
use essiun_core::time::Tick;
use essiun_rp2040::system::Rp2040System;

use crate::output;

#[derive(Args, Clone)]
pub struct RunArgs {
    /// Firmware file (ELF, raw binary, or UF2)
    pub firmware: PathBuf,

    /// Stop after N scheduler steps
    #[arg(long)]
    pub steps: Option<u64>,

    /// Stop at this virtual tick count (default: 100000)
    #[arg(long, default_value_t = 100_000)]
    pub timeout: u64,

    /// Print PC after each step
    #[arg(long)]
    pub trace: bool,

    /// Print full register dump after each step (implies --trace)
    #[arg(long)]
    pub trace_regs: bool,

    /// Print ELF load info and final state summary
    #[arg(long, short)]
    pub verbose: bool,

    /// Set initial GPIO input pins (hex value)
    #[arg(long, value_parser = parse_hex_u32)]
    pub gpio_in: Option<u32>,

    /// Load address for raw binary files (hex, e.g. 0x20000000)
    #[arg(long, value_parser = parse_hex_u32)]
    pub load_addr: Option<u32>,

    /// Initial PC for raw binary files (hex). Defaults to load address.
    #[arg(long, value_parser = parse_hex_u32)]
    pub entry_point: Option<u32>,

    /// Initial SP for raw binary files (hex, default: 0x20042000)
    #[arg(long, value_parser = parse_hex_u32)]
    pub initial_sp: Option<u32>,
}

pub fn parse_hex_u32(s: &str) -> Result<u32, String> {
    let s = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    u32::from_str_radix(s, 16).map_err(|e| format!("invalid hex value: {}", e))
}

/// Result of running firmware.
pub struct RunResult {
    pub uart0_tx: Vec<u8>,
    pub uart1_tx: Vec<u8>,
    pub gpio_out: u32,
    pub gpio_oe: u32,
    pub halted: bool,
    pub halt_reason: Option<String>,
    pub final_tick: Tick,
    pub regs: [u32; 13],
    pub sp: u32,
    pub lr: u32,
    pub pc: u32,
}

/// Load firmware and execute, returning the result.
pub fn execute(args: &RunArgs) -> Result<RunResult, String> {
    let data = std::fs::read(&args.firmware)
        .map_err(|e| format!("failed to read {}: {}", args.firmware.display(), e))?;

    let mut sys = Rp2040System::new();

    if let Some(gpio_in) = args.gpio_in {
        sys.set_gpio_input(gpio_in);
    }

    // Determine format and load
    let firmware_path = args.firmware.to_string_lossy();
    if firmware_path.ends_with(".elf") || is_elf(&data) {
        let result = sys.load_elf(&data).map_err(|e| format!("{}", e))?;
        if args.verbose {
            eprintln!(
                "ELF loaded: entry=0x{:08X} sp=0x{:08X} vtor=0x{:08X} segments={} bytes={}",
                result.entry_point,
                result.initial_sp,
                result.vtor,
                result.segments_loaded,
                result.bytes_loaded
            );
        }
    } else if firmware_path.ends_with(".uf2") || is_uf2(&data) {
        load_uf2(&mut sys, &data, args)?;
    } else if firmware_path.ends_with(".bin") || args.load_addr.is_some() {
        load_raw_bin(&mut sys, &data, args)?;
    } else {
        // Try to detect format from content
        if is_elf(&data) {
            let result = sys.load_elf(&data).map_err(|e| format!("{}", e))?;
            if args.verbose {
                eprintln!(
                    "ELF loaded: entry=0x{:08X} sp=0x{:08X}",
                    result.entry_point, result.initial_sp
                );
            }
        } else {
            return Err(format!(
                "cannot determine firmware format for '{}'. Use --load-addr for raw binaries.",
                args.firmware.display()
            ));
        }
    }

    // Execute
    let trace = args.trace || args.trace_regs;
    let limit = Tick(args.timeout);

    if let Some(steps) = args.steps {
        for _ in 0..steps {
            if sys.is_halted() {
                break;
            }
            if sys.step_one().is_none() {
                break;
            }
            if trace {
                output::print_trace_line(&sys, args.trace_regs);
            }
        }
    } else if trace {
        sys.run_until_with(limit, |sys| {
            output::print_trace_line(sys, args.trace_regs);
        });
    } else {
        sys.run_until(limit);
    }

    let result = RunResult {
        uart0_tx: sys.uart0.drain_tx(),
        uart1_tx: sys.uart1.drain_tx(),
        gpio_out: sys.resolved_gpio.out(),
        gpio_oe: sys.resolved_gpio.oe(),
        halted: sys.is_halted(),
        halt_reason: sys.halt_reason().map(|s| s.to_string()),
        final_tick: sys.current_tick,
        regs: sys.cpu.r,
        sp: if sys.cpu.control & 0x02 != 0 {
            sys.cpu.sp_process
        } else {
            sys.cpu.sp_main
        },
        lr: sys.cpu.lr,
        pc: sys.cpu.pc,
    };

    Ok(result)
}

fn is_elf(data: &[u8]) -> bool {
    data.len() >= 4 && &data[0..4] == b"\x7fELF"
}

fn is_uf2(data: &[u8]) -> bool {
    data.len() >= 4 && data[0] == 0x55 && data[1] == 0x46 && data[2] == 0x32 && data[3] == 0x0A
}

/// UF2 block structure constants.
const UF2_MAGIC_START0: u32 = 0x0A324655;
const UF2_MAGIC_START1: u32 = 0x9E5D5157;
const UF2_MAGIC_END: u32 = 0x0AB16F30;
const UF2_BLOCK_SIZE: usize = 512;

fn load_uf2(sys: &mut Rp2040System, data: &[u8], args: &RunArgs) -> Result<(), String> {
    if !data.len().is_multiple_of(UF2_BLOCK_SIZE) {
        return Err(format!(
            "UF2 file size ({}) is not a multiple of 512",
            data.len()
        ));
    }

    let num_blocks = data.len() / UF2_BLOCK_SIZE;
    let mut total_bytes = 0usize;

    for i in 0..num_blocks {
        let block = &data[i * UF2_BLOCK_SIZE..(i + 1) * UF2_BLOCK_SIZE];

        let magic0 = u32::from_le_bytes(block[0..4].try_into().unwrap());
        let magic1 = u32::from_le_bytes(block[4..8].try_into().unwrap());
        let _flags = u32::from_le_bytes(block[8..12].try_into().unwrap());
        let target_addr = u32::from_le_bytes(block[12..16].try_into().unwrap());
        let payload_size = u32::from_le_bytes(block[16..20].try_into().unwrap()) as usize;
        let _block_no = u32::from_le_bytes(block[20..24].try_into().unwrap());
        let _num_blocks_field = u32::from_le_bytes(block[24..28].try_into().unwrap());
        let magic_end = u32::from_le_bytes(block[508..512].try_into().unwrap());

        if magic0 != UF2_MAGIC_START0 || magic1 != UF2_MAGIC_START1 || magic_end != UF2_MAGIC_END {
            return Err(format!("UF2 block {} has invalid magic", i));
        }

        if payload_size > 476 {
            return Err(format!(
                "UF2 block {} payload size {} exceeds maximum",
                i, payload_size
            ));
        }

        let payload = &block[32..32 + payload_size];
        load_bytes_to_bus(sys, target_addr, payload)?;
        total_bytes += payload_size;
    }

    // Set up Cortex-M reset from vector table at the lowest loaded address
    // UF2 for RP2040 typically targets XIP (0x10000000)
    setup_cortex_m_reset(sys)?;

    if args.verbose {
        eprintln!("UF2 loaded: {} blocks, {} bytes", num_blocks, total_bytes);
    }

    Ok(())
}

fn load_raw_bin(sys: &mut Rp2040System, data: &[u8], args: &RunArgs) -> Result<(), String> {
    let load_addr = args
        .load_addr
        .ok_or("raw binary requires --load-addr (e.g. --load-addr 0x20000000)")?;

    load_bytes_to_bus(sys, load_addr, data)?;

    let entry = args.entry_point.unwrap_or(load_addr);
    let sp = args.initial_sp.unwrap_or(0x20042000);

    sys.cpu.pc = entry;
    sys.cpu.sp_main = sp;

    if args.verbose {
        eprintln!(
            "Raw binary loaded: addr=0x{:08X} size={} entry=0x{:08X} sp=0x{:08X}",
            load_addr,
            data.len(),
            entry,
            sp
        );
    }

    Ok(())
}

fn load_bytes_to_bus(sys: &mut Rp2040System, addr: u32, data: &[u8]) -> Result<(), String> {
    let end = addr as u64 + data.len() as u64;
    // Route to the appropriate memory region with bounds check
    if addr < 0x00004000 && end <= 0x00004000 {
        sys.bus.rom_mut().load(addr, data);
    } else if addr >= 0x10000000 && end <= 0x10200000 {
        sys.bus.xip_mut().load(addr, data);
    } else if addr >= 0x20000000 && end <= 0x20042000 {
        sys.bus.sram_mut().load(addr, data);
    } else {
        return Err(format!(
            "load at 0x{:08X} ({} bytes) exceeds supported memory region bounds",
            addr,
            data.len()
        ));
    }
    Ok(())
}

fn setup_cortex_m_reset(sys: &mut Rp2040System) -> Result<(), String> {
    // Try to read vector table from known base addresses.
    // NOTE: Standard RP2040 UF2 images with boot2 place the application vector
    // table at 0x10000100, not 0x10000000. This simple heuristic only handles
    // UF2 files without boot2 (e.g., SRAM-only images). Full boot2 support
    // requires parsing the boot2 stub to find the actual application entry.
    let vtor_candidates: &[u32] = &[0x10000100, 0x10000000, 0x00000000, 0x20000000];

    for &vtor in vtor_candidates {
        if let (Some(sp), Some(reset)) = (read_word(sys, vtor), read_word(sys, vtor + 4))
            && sp != 0
            && reset != 0
        {
            sys.cpu.sp_main = sp;
            sys.cpu.pc = reset & !1; // Clear Thumb bit
            sys.nvic.write_reg(0xE000ED08, vtor);
            return Ok(());
        }
    }

    Err("could not find valid vector table in loaded UF2 data".to_string())
}

fn read_word(sys: &Rp2040System, addr: u32) -> Option<u32> {
    if addr < 0x00004000 {
        sys.bus.rom().read32(addr)
    } else if (0x10000000..0x10200000).contains(&addr) {
        sys.bus.xip().read32(addr)
    } else if (0x20000000..0x20042000).contains(&addr) {
        sys.bus.sram().read32(addr)
    } else {
        None
    }
}

/// Run subcommand: execute firmware and print UART output.
pub fn cmd_run(args: &RunArgs) -> i32 {
    match execute(args) {
        Ok(result) => {
            // Print UART output to stdout
            if !result.uart0_tx.is_empty() {
                let text = String::from_utf8_lossy(&result.uart0_tx);
                print!("{}", text);
            }

            if args.verbose {
                output::print_summary(&result);
            }

            if result.halted {
                if let Some(reason) = &result.halt_reason {
                    eprintln!("HALTED: {}", reason);
                }
                1
            } else {
                0
            }
        }
        Err(e) => {
            eprintln!("error: {}", e);
            2
        }
    }
}
