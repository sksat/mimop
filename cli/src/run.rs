use std::path::PathBuf;

use clap::Args;
use essiun_circuit::graph::CircuitGraph;
use essiun_circuit::runtime::ExternalCircuit;
use essiun_core::profile::ProfileCounters;
use essiun_core::time::Tick;
use essiun_rp_pico::PicoSystem;
use essiun_rp2040::system::Rp2040System;
use essiun_xiao_rp2040::XiaoRp2040System;

use crate::output;

/// Board selection for the emulator.
#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Board {
    /// Raspberry Pi Pico
    Pico,
    /// Seeeduino XIAO RP2040
    #[value(name = "xiao-rp2040")]
    XiaoRp2040,
}

#[derive(Args, Clone)]
pub struct RunArgs {
    /// Firmware file (ELF, raw binary, or UF2)
    pub firmware: PathBuf,

    /// Board to emulate
    #[arg(long, value_enum, default_value_t = Board::Pico)]
    pub board: Board,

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

    /// External circuit definition file (JSON)
    #[arg(long)]
    pub circuit: Option<PathBuf>,

    /// Press a button at startup (device index, can be repeated)
    #[arg(long)]
    pub press_button: Vec<usize>,

    /// Print profiling counters after execution
    #[arg(long)]
    pub profile: bool,
}

pub fn parse_hex_u32(s: &str) -> Result<u32, String> {
    let s = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    u32::from_str_radix(s, 16).map_err(|e| format!("invalid hex value: {}", e))
}

/// Device state snapshot for CLI output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceStateSnapshot {
    Led { on: bool },
    PushButton { pressed: bool },
}

/// Final state of a circuit device.
#[derive(Debug)]
pub struct CircuitDeviceInfo {
    pub index: usize,
    pub label: String,
    pub state: DeviceStateSnapshot,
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
    pub circuit_devices: Vec<CircuitDeviceInfo>,
    pub profile: ProfileCounters,
}

// --- BoardSystem: CLI-local board abstraction ---

/// CLI-local enum that wraps board-specific System types.
/// Absorbs type differences so `execute()` doesn't need board-specific branches.
enum BoardSystem {
    Pico(PicoSystem),
    XiaoRp2040(XiaoRp2040System),
}

impl BoardSystem {
    fn new(board: Board) -> Self {
        match board {
            Board::Pico => BoardSystem::Pico(PicoSystem::new()),
            Board::XiaoRp2040 => BoardSystem::XiaoRp2040(XiaoRp2040System::new()),
        }
    }

    fn soc(&self) -> &Rp2040System {
        match self {
            BoardSystem::Pico(s) => s.soc(),
            BoardSystem::XiaoRp2040(s) => s.soc(),
        }
    }

    fn soc_mut(&mut self) -> &mut Rp2040System {
        match self {
            BoardSystem::Pico(s) => s.soc_mut(),
            BoardSystem::XiaoRp2040(s) => s.soc_mut(),
        }
    }

    fn step_one(&mut self) -> Option<Tick> {
        match self {
            BoardSystem::Pico(s) => s.step_one(),
            BoardSystem::XiaoRp2040(s) => s.step_one(),
        }
    }

    fn run_until(&mut self, limit: Tick) {
        match self {
            BoardSystem::Pico(s) => s.run_until(limit),
            BoardSystem::XiaoRp2040(s) => s.run_until(limit),
        }
    }

    fn is_halted(&self) -> bool {
        match self {
            BoardSystem::Pico(s) => s.is_halted(),
            BoardSystem::XiaoRp2040(s) => s.is_halted(),
        }
    }

    fn set_gpio_input(&mut self, value: u32) {
        match self {
            BoardSystem::Pico(s) => s.set_gpio_input(value),
            BoardSystem::XiaoRp2040(s) => s.set_gpio_input(value),
        }
    }

    fn load_circuit(&mut self, graph: &CircuitGraph) -> Result<(), String> {
        match self {
            BoardSystem::Pico(s) => s.load_circuit(graph).map_err(|e| format!("{:?}", e)),
            BoardSystem::XiaoRp2040(s) => s.load_circuit(graph).map_err(|e| format!("{:?}", e)),
        }
    }

    fn press_button(&mut self, idx: usize) -> Result<(), String> {
        match self {
            BoardSystem::Pico(s) => s.press_button(idx).map_err(|e| format!("{:?}", e)),
            BoardSystem::XiaoRp2040(s) => s.press_button(idx).map_err(|e| format!("{:?}", e)),
        }
    }

    fn circuit(&self) -> Option<&ExternalCircuit> {
        match self {
            BoardSystem::Pico(s) => s.circuit(),
            BoardSystem::XiaoRp2040(s) => s.circuit(),
        }
    }
}

/// Load firmware and execute, returning the result.
pub fn execute(args: &RunArgs) -> Result<RunResult, String> {
    let data = std::fs::read(&args.firmware)
        .map_err(|e| format!("failed to read {}: {}", args.firmware.display(), e))?;

    let mut sys = BoardSystem::new(args.board);

    if let Some(gpio_in) = args.gpio_in {
        sys.set_gpio_input(gpio_in);
    }

    // Load external circuit if specified
    let circuit_graph = if let Some(circuit_path) = &args.circuit {
        let json = std::fs::read_to_string(circuit_path)
            .map_err(|e| format!("failed to read {}: {}", circuit_path.display(), e))?;
        let graph: CircuitGraph =
            serde_json::from_str(&json).map_err(|e| format!("invalid circuit JSON: {}", e))?;
        sys.load_circuit(&graph).map_err(|e| {
            format!(
                "circuit validation failed in {}: {}",
                circuit_path.display(),
                e
            )
        })?;
        if args.verbose {
            eprintln!(
                "Circuit loaded: {} devices from {}",
                sys.circuit().unwrap().device_count(),
                circuit_path.display()
            );
        }
        Some(graph)
    } else {
        None
    };

    // Validate: --press-button requires --circuit
    if !args.press_button.is_empty() && args.circuit.is_none() {
        return Err("--press-button requires --circuit".to_string());
    }

    // Press buttons at startup
    for &btn_idx in &args.press_button {
        sys.press_button(btn_idx)
            .map_err(|e| format!("--press-button {}: {}", btn_idx, e))?;
        if args.verbose {
            eprintln!("Button {} pressed", btn_idx);
        }
    }

    // Determine format and load firmware
    let firmware_path = args.firmware.to_string_lossy();
    if firmware_path.ends_with(".elf") || is_elf(&data) {
        let result = sys
            .soc_mut()
            .load_elf(&data)
            .map_err(|e| format!("{}", e))?;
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
        load_uf2(sys.soc_mut(), &data, args)?;
    } else if firmware_path.ends_with(".bin") || args.load_addr.is_some() {
        load_raw_bin(sys.soc_mut(), &data, args)?;
    } else {
        // Try to detect format from content
        if is_elf(&data) {
            let result = sys
                .soc_mut()
                .load_elf(&data)
                .map_err(|e| format!("{}", e))?;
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
                output::print_trace_line(sys.soc(), args.trace_regs);
            }
        }
    } else if trace {
        // Cannot use run_until_with through BoardSystem, so step manually
        while sys.soc().current_tick < limit && !sys.is_halted() {
            if sys.step_one().is_none() {
                break;
            }
            output::print_trace_line(sys.soc(), args.trace_regs);
        }
    } else {
        sys.run_until(limit);
    }

    // Collect circuit device states
    let circuit_devices = collect_circuit_devices(&sys, circuit_graph.as_ref());

    let soc = sys.soc_mut();
    let result = RunResult {
        uart0_tx: soc.uart0.drain_tx(),
        uart1_tx: soc.uart1.drain_tx(),
        gpio_out: soc.resolved_gpio.out(),
        gpio_oe: soc.resolved_gpio.oe(),
        halted: soc.is_halted(),
        halt_reason: soc.halt_reason().map(|s| s.to_string()),
        final_tick: soc.current_tick,
        regs: soc.core0.cpu.r,
        sp: if soc.core0.cpu.control & 0x02 != 0 {
            soc.core0.cpu.sp_process
        } else {
            soc.core0.cpu.sp_main
        },
        lr: soc.core0.cpu.lr,
        pc: soc.core0.cpu.pc,
        circuit_devices,
        profile: soc.profile.clone(),
    };

    Ok(result)
}

fn collect_circuit_devices(
    sys: &BoardSystem,
    graph: Option<&CircuitGraph>,
) -> Vec<CircuitDeviceInfo> {
    let (Some(circuit), Some(graph)) = (sys.circuit(), graph) else {
        return Vec::new();
    };
    (0..circuit.device_count())
        .filter_map(|i| {
            let state = circuit.device_state(i)?;
            let label = graph
                .devices
                .get(i)
                .map_or("?".to_string(), |d| d.label.clone());
            let snapshot = match state {
                essiun_circuit::runtime::DeviceState::Led { on } => {
                    DeviceStateSnapshot::Led { on: *on }
                }
                essiun_circuit::runtime::DeviceState::PushButton { pressed } => {
                    DeviceStateSnapshot::PushButton { pressed: *pressed }
                }
            };
            Some(CircuitDeviceInfo {
                index: i,
                label,
                state: snapshot,
            })
        })
        .collect()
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

    sys.core0.cpu.pc = entry;
    sys.core0.cpu.sp_main = sp;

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
            sys.core0.cpu.sp_main = sp;
            sys.core0.cpu.pc = reset & !1; // Clear Thumb bit
            sys.core0.nvic.write_reg(0xE000ED08, vtor);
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

            if args.profile {
                eprintln!("--- Profile ---");
                eprintln!("{}", result.profile);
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
