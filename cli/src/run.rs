use std::path::PathBuf;

use clap::Args;
use essiun_arduino_uno::ArduinoUnoSystem;
use essiun_circuit::graph::CircuitGraph;
use essiun_circuit::runtime::ExternalCircuit;
use essiun_core::board::BoardSystem as BoardSystemTrait;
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
    /// Arduino UNO (ATmega328P)
    #[value(name = "arduino-uno")]
    ArduinoUno,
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

    /// Start GDB RSP server on the given port (e.g. --gdb 1234).
    /// The emulator will wait for a GDB connection before executing.
    #[arg(long)]
    pub gdb: Option<u16>,

    /// Enable RTT (Real-Time Transfer) output. Polls the RTT control block
    /// and prints data from up channel 0 to stderr.
    /// The control block address is read from the _SEGGER_RTT ELF symbol,
    /// or found by scanning SRAM if the symbol is not present.
    #[arg(long)]
    pub rtt: bool,

    /// Start BMP remote server on the given port. probe-rs connects via:
    ///   probe-rs run --probe 1d50:6018:127.0.0.1:<PORT> firmware.elf
    #[arg(long)]
    pub bmp: Option<u16>,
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
    ArduinoUno(ArduinoUnoSystem),
}

impl BoardSystem {
    fn new(board: Board) -> Self {
        match board {
            Board::Pico => BoardSystem::Pico(PicoSystem::new()),
            Board::XiaoRp2040 => BoardSystem::XiaoRp2040(XiaoRp2040System::new()),
            Board::ArduinoUno => BoardSystem::ArduinoUno(ArduinoUnoSystem::new()),
        }
    }

    /// Access the RP2040 SoC. Returns None for non-RP2040 boards.
    fn rp2040_soc(&self) -> Option<&Rp2040System> {
        match self {
            BoardSystem::Pico(s) => Some(s.soc()),
            BoardSystem::XiaoRp2040(s) => Some(s.soc()),
            BoardSystem::ArduinoUno(_) => None,
        }
    }

    /// Mutable access to the RP2040 SoC. Returns None for non-RP2040 boards.
    fn rp2040_soc_mut(&mut self) -> Option<&mut Rp2040System> {
        match self {
            BoardSystem::Pico(s) => Some(s.soc_mut()),
            BoardSystem::XiaoRp2040(s) => Some(s.soc_mut()),
            BoardSystem::ArduinoUno(_) => None,
        }
    }

    fn step_one(&mut self) -> Option<Tick> {
        match self {
            BoardSystem::Pico(s) => s.step_one(),
            BoardSystem::XiaoRp2040(s) => s.step_one(),
            BoardSystem::ArduinoUno(s) => {
                if BoardSystemTrait::step_one(s) {
                    Some(BoardSystemTrait::current_tick(s))
                } else {
                    None
                }
            }
        }
    }

    fn run_until(&mut self, limit: Tick) {
        match self {
            BoardSystem::Pico(s) => s.run_until(limit),
            BoardSystem::XiaoRp2040(s) => s.run_until(limit),
            BoardSystem::ArduinoUno(s) => {
                BoardSystemTrait::run_until(s, limit);
            }
        }
    }

    fn is_halted(&self) -> bool {
        match self {
            BoardSystem::Pico(s) => s.is_halted(),
            BoardSystem::XiaoRp2040(s) => s.is_halted(),
            BoardSystem::ArduinoUno(s) => BoardSystemTrait::is_halted(s),
        }
    }

    fn current_tick(&self) -> Tick {
        match self {
            BoardSystem::Pico(s) => BoardSystemTrait::current_tick(s),
            BoardSystem::XiaoRp2040(s) => BoardSystemTrait::current_tick(s),
            BoardSystem::ArduinoUno(s) => BoardSystemTrait::current_tick(s),
        }
    }

    fn set_gpio_input(&mut self, value: u32) {
        match self {
            BoardSystem::Pico(s) => s.set_gpio_input(value),
            BoardSystem::XiaoRp2040(s) => s.set_gpio_input(value),
            BoardSystem::ArduinoUno(_) => {} // Not yet supported for AVR
        }
    }

    fn load_circuit(&mut self, graph: &CircuitGraph) -> Result<(), String> {
        match self {
            BoardSystem::Pico(s) => s.load_circuit(graph).map_err(|e| format!("{:?}", e)),
            BoardSystem::XiaoRp2040(s) => s.load_circuit(graph).map_err(|e| format!("{:?}", e)),
            BoardSystem::ArduinoUno(_) => Err("circuit not yet supported for Arduino UNO".into()),
        }
    }

    fn press_button(&mut self, idx: usize) -> Result<(), String> {
        match self {
            BoardSystem::Pico(s) => s.press_button(idx).map_err(|e| format!("{:?}", e)),
            BoardSystem::XiaoRp2040(s) => s.press_button(idx).map_err(|e| format!("{:?}", e)),
            BoardSystem::ArduinoUno(_) => Err("circuit not yet supported for Arduino UNO".into()),
        }
    }

    fn circuit(&self) -> Option<&ExternalCircuit> {
        match self {
            BoardSystem::Pico(s) => s.circuit(),
            BoardSystem::XiaoRp2040(s) => s.circuit(),
            BoardSystem::ArduinoUno(_) => None,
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

    // Validate: --rtt only supported on RP2040 boards
    if args.rtt && matches!(args.board, Board::ArduinoUno) {
        return Err("--rtt is only supported for RP2040 boards".to_string());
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
    match &mut sys {
        BoardSystem::ArduinoUno(s) => {
            if firmware_path.ends_with(".bin") || args.load_addr.is_some() {
                // Raw binary: load directly into flash
                let addr = args.load_addr.unwrap_or(0) as usize;
                s.soc_mut().load_flash(addr, &data);
                if args.verbose {
                    eprintln!("Raw binary loaded: addr=0x{:04X} size={}", addr, data.len());
                }
            } else if firmware_path.ends_with(".hex") || is_ihex(&data) {
                let bytes = load_ihex(s.soc_mut(), &data)?;
                if args.verbose {
                    eprintln!("Intel HEX loaded: {} bytes into flash", bytes);
                }
            } else {
                // ELF
                BoardSystemTrait::load_elf(s, &data)
                    .map_err(|e| format!("failed to load firmware: {}", e))?;
                if args.verbose {
                    eprintln!("AVR ELF loaded: {} bytes", data.len());
                }
            }
        }
        _ => {
            // RP2040 boards
            let soc = sys.rp2040_soc_mut().unwrap();
            if firmware_path.ends_with(".elf") || is_elf(&data) {
                let result = soc.load_elf(&data).map_err(|e| format!("{}", e))?;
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
                load_uf2(soc, &data, args)?;
            } else if firmware_path.ends_with(".bin") || args.load_addr.is_some() {
                load_raw_bin(soc, &data, args)?;
            } else if is_elf(&data) {
                let result = soc.load_elf(&data).map_err(|e| format!("{}", e))?;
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
    }

    // GDB server mode: if --gdb is specified, start GDB RSP server
    if let Some(gdb_port) = args.gdb {
        if matches!(args.board, Board::ArduinoUno) {
            return Err("--gdb is only supported for RP2040 boards".to_string());
        }
        if args.circuit.is_some() {
            return Err("--gdb and --circuit cannot be used together (GDB mode bypasses board-level circuit propagation)".to_string());
        }
        if args.rtt {
            return Err("--gdb and --rtt cannot be used together (RTT polling is not supported in GDB server mode)".to_string());
        }
        if args.bmp.is_some() {
            return Err("--gdb and --bmp cannot be used together".to_string());
        }
        let soc = sys.rp2040_soc_mut().unwrap();
        let loaded_soc = std::mem::replace(soc, Rp2040System::new());
        return run_gdb_server(loaded_soc, gdb_port);
    }

    // BMP remote server mode
    if let Some(bmp_port) = args.bmp {
        if matches!(args.board, Board::ArduinoUno) {
            return Err("--bmp is only supported for RP2040 boards".to_string());
        }
        if args.gdb.is_some() {
            return Err("--bmp and --gdb cannot be used together".to_string());
        }
        if args.circuit.is_some() {
            return Err("--bmp and --circuit cannot be used together".to_string());
        }
        if args.rtt {
            return Err("--bmp and --rtt cannot be used together (RTT polling is not supported in BMP server mode)".to_string());
        }
        let soc = sys.rp2040_soc_mut().unwrap();
        let loaded_soc = std::mem::replace(soc, Rp2040System::new());
        let final_soc = essiun_rp2040::bmp_server::run_bmp_server(loaded_soc, bmp_port)
            .map_err(|e| format!("BMP server error: {}", e))?;
        return Ok(RunResult {
            uart0_tx: Vec::new(),
            uart1_tx: Vec::new(),
            gpio_out: final_soc.resolved_gpio.out(),
            gpio_oe: final_soc.resolved_gpio.oe(),
            halted: final_soc.is_halted(),
            halt_reason: final_soc.halt_reason().map(|s| s.to_string()),
            final_tick: final_soc.current_tick,
            regs: final_soc.core0.cpu.r,
            sp: final_soc.core0.cpu.sp_main,
            lr: final_soc.core0.cpu.lr,
            pc: final_soc.core0.cpu.pc,
            circuit_devices: Vec::new(),
            profile: final_soc.profile.clone(),
        });
    }

    // Execute
    let trace = args.trace || args.trace_regs;
    let limit = Tick(args.timeout);

    // RTT reader — initialized if --rtt is set (already validated for RP2040 only)
    let mut rtt_reader = if args.rtt {
        let reader = RttReader::new(&data);
        if args.verbose {
            if let Some(addr) = reader.symbol_addr {
                eprintln!("RTT: _SEGGER_RTT symbol at {:#010x}", addr);
            } else {
                eprintln!("RTT: no ELF symbol, will scan SRAM each poll");
            }
            if reader.defmt.is_some() {
                eprintln!("RTT: defmt decoder active");
            }
        }
        Some(reader)
    } else {
        None
    };

    // RTT polling interval: match real hardware (probe-rs polls at ~100ms).
    // At 125MHz, 100ms = 12_500_000 ticks.
    const RTT_POLL_TICKS: u64 = 12_500_000;

    if let Some(steps) = args.steps {
        let mut step_count = 0u64;
        let mut last_rtt_tick = sys.current_tick().0;
        for _ in 0..steps {
            if sys.is_halted() {
                break;
            }
            if sys.step_one().is_none() {
                break;
            }
            step_count += 1;
            if trace {
                if let Some(soc) = sys.rp2040_soc() {
                    output::print_trace_line(soc, args.trace_regs);
                } else if let BoardSystem::ArduinoUno(s) = &sys {
                    output::print_avr_trace_line(s.soc(), args.trace_regs);
                }
            }
            // Poll RTT at intervals
            if let Some(ref mut reader) = rtt_reader {
                let now = sys.current_tick().0;
                if now - last_rtt_tick >= RTT_POLL_TICKS || step_count == steps {
                    if let Some(soc) = sys.rp2040_soc_mut() {
                        reader.poll(soc);
                    }
                    last_rtt_tick = now;
                }
            }
        }
    } else if trace {
        let is_rp2040_trace = sys.rp2040_soc().is_some();
        if is_rp2040_trace {
            let mut current = sys.rp2040_soc().unwrap().current_tick;
            let mut last_rtt_tick = current.0;
            while current < limit && !sys.is_halted() {
                if sys.step_one().is_none() {
                    break;
                }
                if let Some(soc) = sys.rp2040_soc() {
                    output::print_trace_line(soc, args.trace_regs);
                    current = soc.current_tick;
                }
                if let Some(ref mut reader) = rtt_reader
                    && current.0 - last_rtt_tick >= RTT_POLL_TICKS
                    && let Some(soc) = sys.rp2040_soc_mut()
                {
                    reader.poll(soc);
                    last_rtt_tick = current.0;
                }
            }
        } else if let BoardSystem::ArduinoUno(s) = &mut sys {
            while BoardSystemTrait::current_tick(s) < limit && !BoardSystemTrait::is_halted(s) {
                if !BoardSystemTrait::step_one(s) {
                    break;
                }
                output::print_avr_trace_line(s.soc(), args.trace_regs);
            }
        }
    } else if rtt_reader.is_some() {
        // RTT-only mode: run in batches, poll RTT between batches
        while sys.current_tick() < limit && !sys.is_halted() {
            let batch_end = std::cmp::min(Tick(sys.current_tick().0 + RTT_POLL_TICKS), limit);
            sys.run_until(batch_end);

            if let Some(ref mut reader) = rtt_reader
                && let Some(soc) = sys.rp2040_soc_mut()
            {
                reader.poll(soc);
            }
        }
    } else {
        sys.run_until(limit);
    }

    // Final RTT poll to flush any remaining data
    if let Some(ref mut reader) = rtt_reader
        && let Some(soc) = sys.rp2040_soc_mut()
    {
        reader.poll(soc);
    }

    // Collect circuit device states
    let circuit_devices = collect_circuit_devices(&sys, circuit_graph.as_ref());

    // Collect results based on board type
    let result = if let Some(soc) = sys.rp2040_soc_mut() {
        RunResult {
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
        }
    } else if let BoardSystem::ArduinoUno(s) = &mut sys {
        let gpio = BoardSystemTrait::gpio_output_state(s);
        // Snapshot AVR CPU state before draining UART (avoids borrow conflict)
        let avr_regs = s.soc().cpu.r;
        let avr_sp = s.soc().cpu.sp;
        let avr_pc = s.soc().cpu.pc;
        let mut regs = [0u32; 13];
        for (i, r) in regs.iter_mut().enumerate() {
            *r = avr_regs[i] as u32;
        }
        RunResult {
            uart0_tx: BoardSystemTrait::drain_uart_tx(s, 0),
            uart1_tx: Vec::new(),
            gpio_out: gpio.output,
            gpio_oe: gpio.output_enable,
            halted: BoardSystemTrait::is_halted(s),
            halt_reason: BoardSystemTrait::halt_reason(s).map(|s| s.to_string()),
            final_tick: BoardSystemTrait::current_tick(s),
            regs,
            sp: avr_sp as u32,
            lr: 0,
            pc: avr_pc * 2, // word address → byte address
            circuit_devices,
            profile: ProfileCounters::default(),
        }
    } else {
        unreachable!()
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

fn is_ihex(data: &[u8]) -> bool {
    data.first() == Some(&b':')
}

/// Load Intel HEX data into AVR flash. Returns total bytes loaded.
fn load_ihex(
    sys: &mut essiun_atmega328p::system::Atmega328pSystem,
    data: &[u8],
) -> Result<usize, String> {
    let text =
        std::str::from_utf8(data).map_err(|e| format!("HEX file is not valid UTF-8: {}", e))?;
    let reader = ihex::Reader::new(text);

    let mut base_addr: u32 = 0;
    let mut total_bytes: usize = 0;

    for result in reader {
        let record = result.map_err(|e| format!("HEX parse error: {}", e))?;
        match record {
            ihex::Record::Data { offset, value } => {
                let addr = base_addr + offset as u32;
                sys.load_flash(addr as usize, &value);
                total_bytes += value.len();
            }
            ihex::Record::ExtendedLinearAddress(upper) => {
                base_addr = (upper as u32) << 16;
            }
            ihex::Record::ExtendedSegmentAddress(segment) => {
                base_addr = (segment as u32) << 4;
            }
            ihex::Record::EndOfFile => break,
            // StartSegmentAddress / StartLinearAddress: entry point hints, ignored for AVR
            _ => {}
        }
    }

    // AVR starts at reset vector (flash 0x0000)
    sys.cpu.pc = 0;

    Ok(total_bytes)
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
    // VTOR is not set for raw binaries — use 0 (Cortex-M default).
    // The raw binary doesn't necessarily have a vector table at load_addr.
    sys.set_boot_params(entry, sp, 0);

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
            let entry = reset & !1; // Clear Thumb bit
            sys.core0.cpu.sp_main = sp;
            sys.core0.cpu.pc = entry;
            sys.core0.nvic.write_reg(0xE000ED08, vtor);
            sys.set_boot_params(entry, sp, vtor);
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

// ---------------------------------------------------------------------------
// GDB RSP server
// ---------------------------------------------------------------------------

fn run_gdb_server(sys: Rp2040System, port: u16) -> Result<RunResult, String> {
    use gdbstub::conn::ConnectionExt;
    use gdbstub::stub::{DisconnectReason, GdbStub, MultiThreadStopReason, run_blocking};
    use gdbstub::target::Target;
    use std::net::TcpListener;

    use essiun_rp2040::debugger::{GdbTarget, RunEvent};

    let addr = format!("127.0.0.1:{}", port);
    eprintln!("Waiting for GDB connection on {}...", addr);

    let listener = TcpListener::bind(&addr).map_err(|e| format!("bind failed: {}", e))?;
    let (stream, peer) = listener
        .accept()
        .map_err(|e| format!("accept failed: {}", e))?;
    eprintln!("GDB connected from {}", peer);

    let mut target = GdbTarget::new(sys);
    let gdb = GdbStub::new(stream);

    enum EmuEventLoop {}
    impl run_blocking::BlockingEventLoop for EmuEventLoop {
        type Target = GdbTarget;
        type Connection = std::net::TcpStream;
        type StopReason = MultiThreadStopReason<u32>;

        fn wait_for_stop_reason(
            target: &mut GdbTarget,
            conn: &mut Self::Connection,
        ) -> Result<
            run_blocking::Event<Self::StopReason>,
            run_blocking::WaitForStopReasonError<
                <Self::Target as Target>::Error,
                <Self::Connection as gdbstub::conn::Connection>::Error,
            >,
        > {
            let poll_incoming = || conn.peek().map(|b| b.is_some()).unwrap_or(true);

            match target.run_until_event(poll_incoming) {
                RunEvent::Stop(reason) => Ok(run_blocking::Event::TargetStopped(reason)),
                RunEvent::IncomingData => {
                    let byte = conn
                        .read()
                        .map_err(run_blocking::WaitForStopReasonError::Connection)?;
                    Ok(run_blocking::Event::IncomingData(byte))
                }
            }
        }

        fn on_interrupt(
            _target: &mut GdbTarget,
        ) -> Result<Option<MultiThreadStopReason<u32>>, <GdbTarget as Target>::Error> {
            Ok(Some(MultiThreadStopReason::Signal(
                gdbstub::common::Signal::SIGINT,
            )))
        }
    }

    match gdb.run_blocking::<EmuEventLoop>(&mut target) {
        Ok(reason) => {
            match reason {
                DisconnectReason::Disconnect => eprintln!("GDB client disconnected."),
                DisconnectReason::TargetExited(code) => {
                    eprintln!("Target exited with code {}", code)
                }
                DisconnectReason::TargetTerminated(sig) => {
                    eprintln!("Target terminated with signal {:?}", sig)
                }
                DisconnectReason::Kill => eprintln!("GDB kill command received."),
            }
            // Return a minimal result
            let soc = &target.sys;
            Ok(RunResult {
                uart0_tx: Vec::new(),
                uart1_tx: Vec::new(),
                gpio_out: soc.resolved_gpio.out(),
                gpio_oe: soc.resolved_gpio.oe(),
                halted: soc.is_halted(),
                halt_reason: soc.halt_reason().map(|s| s.to_string()),
                final_tick: soc.current_tick,
                regs: soc.core0.cpu.r,
                sp: soc.core0.cpu.sp_main,
                lr: soc.core0.cpu.lr,
                pc: soc.core0.cpu.pc,
                circuit_devices: Vec::new(),
                profile: soc.profile.clone(),
            })
        }
        Err(e) => Err(format!("GDB server error: {:?}", e)),
    }
}

// ---------------------------------------------------------------------------
// RTT reader — polls RTT control block and reads data from up channels
// ---------------------------------------------------------------------------

/// RTT reader that polls the emulator's memory for RTT data.
///
/// Matches real hardware behavior: probe-rs polls RTT at ~100ms intervals.
/// The reader finds the control block (via ELF symbol or SRAM scan),
/// reads the ring buffer, and writes back the updated read_offset.
struct RttReader {
    /// Address of the RTT control block (None until found).
    cb_addr: Option<u32>,
    /// Address hint from ELF symbol (used to re-check magic each poll).
    symbol_addr: Option<u32>,
    /// Cached channel state: (buffer_ptr, buffer_size, last read_offset).
    channel: Option<(u32, u32, u32)>,
    /// defmt stream decoder (None if ELF has no defmt metadata).
    defmt: Option<DefmtDecoder>,
}

/// Wrapper around defmt-decoder for streaming frame decode.
///
/// SAFETY: `_table` must be listed after `decoder` so that `decoder` is dropped
/// first (Rust drops fields in declaration order). The decoder borrows from the
/// table via `new_stream_decoder()`. We use an unsafe lifetime extension because
/// the Table is heap-allocated and never moved.
struct DefmtDecoder {
    decoder: Box<dyn defmt_decoder::StreamDecoder + Send + Sync>,
    locs: Option<defmt_decoder::Locations>,
    _table: Box<defmt_decoder::Table>,
}

impl RttReader {
    /// Create a new RTT reader. Tries to find _SEGGER_RTT from ELF symbols.
    /// If the ELF contains defmt metadata, also creates a defmt decoder.
    fn new(elf_data: &[u8]) -> Self {
        let symbol_addr = Self::find_rtt_symbol(elf_data);
        let defmt = Self::try_create_defmt_decoder(elf_data);
        RttReader {
            cb_addr: None,
            symbol_addr,
            channel: None,
            defmt,
        }
    }

    /// Try to create a defmt decoder from ELF metadata.
    fn try_create_defmt_decoder(elf_data: &[u8]) -> Option<DefmtDecoder> {
        let table = defmt_decoder::Table::parse(elf_data).ok()??;
        let locs = table.get_locations(elf_data).ok();

        // Box the table so it has a stable address, then create the decoder.
        // SAFETY: The decoder borrows from the table. We keep both alive in
        // DefmtDecoder. The table is boxed and never moved. decoder is dropped
        // before _table (Rust drops fields in declaration order).
        let table = Box::new(table);
        let table_ptr: *const defmt_decoder::Table = &*table;
        // SAFETY: table is heap-allocated (Box) and never moved. The decoder
        // borrows from it. DefmtDecoder drops decoder before _table.
        let table_ref: &'static defmt_decoder::Table = unsafe { &*table_ptr };
        let decoder = table_ref.new_stream_decoder();

        Some(DefmtDecoder {
            decoder,
            locs,
            _table: table,
        })
    }

    /// Look up _SEGGER_RTT symbol address from ELF.
    fn find_rtt_symbol(elf_data: &[u8]) -> Option<u32> {
        use object::{Object, ObjectSymbol};
        let file = object::File::parse(elf_data).ok()?;
        for sym in file.symbols() {
            if let Ok("_SEGGER_RTT") = sym.name() {
                return Some(sym.address() as u32);
            }
        }
        None
    }

    /// Poll RTT: read control block, extract data, write back read_offset.
    fn poll(&mut self, sys: &mut Rp2040System) {
        use essiun_core::debug::DebugTarget;
        use essiun_core::rtt;

        // Find control block if not yet known.
        // Re-scans each poll — firmware may initialize RTT after startup.
        if self.cb_addr.is_none() {
            if let Some(sym_addr) = self.symbol_addr {
                // ELF symbol known: just check magic at that address
                let mut magic_buf = [0u8; 16];
                if sys.read_memory(sym_addr, &mut magic_buf) == 16 && magic_buf == rtt::RTT_ID {
                    self.cb_addr = Some(sym_addr);
                    eprintln!("RTT: control block at {:#010x} (from ELF symbol)", sym_addr);
                }
            } else {
                // No ELF symbol: scan SRAM for RTT magic
                let sram_base = 0x20000000u32;
                let sram_size = 264 * 1024;
                let mut sram = vec![0u8; sram_size];
                sys.read_memory(sram_base, &mut sram);
                if let Some(offset) = rtt::scan_for_rtt(&sram) {
                    self.cb_addr = Some(sram_base + offset as u32);
                    eprintln!(
                        "RTT: found control block at {:#010x} (SRAM scan)",
                        self.cb_addr.unwrap()
                    );
                }
            }
        }

        let cb_addr = match self.cb_addr {
            Some(addr) => addr,
            None => return, // Not found yet, try again next poll
        };

        // Parse header if channel not yet cached
        if self.channel.is_none() {
            let mut header_buf = [0u8; 24];
            if sys.read_memory(cb_addr, &mut header_buf) < 24 {
                return;
            }
            let header = match rtt::RttHeader::parse(&header_buf) {
                Some(h) => h,
                None => {
                    // Magic not yet written — firmware hasn't initialized RTT yet
                    self.cb_addr = None;
                    return;
                }
            };
            if header.max_up_channels == 0 {
                return;
            }
            // Read channel 0 descriptor
            let mut ch_buf = [0u8; 24];
            if sys.read_memory(cb_addr + 24, &mut ch_buf) < 24 {
                return;
            }
            if let Some(ch) = rtt::RttChannel::parse_32(&ch_buf)
                && ch.is_active()
                && ch.buffer_size > 0
                && ch.buffer_size <= 64 * 1024  // Sanity: max 64KB per channel
                && ch.buffer_ptr >= 0x20000000   // Must be in SRAM
                && ch.buffer_ptr < 0x20042000
                && ch.read_offset < ch.buffer_size
                && ch.write_offset < ch.buffer_size
            {
                self.channel = Some((ch.buffer_ptr, ch.buffer_size, ch.read_offset));

                // Only enable defmt decode if the channel name is "defmt"
                // (defmt-rtt sets name to "defmt\0", rtt-target uses user-chosen names)
                if self.defmt.is_some() && ch.name_ptr != 0 {
                    let mut name_buf = [0u8; 6];
                    if sys.read_memory(ch.name_ptr, &mut name_buf) >= 5
                        && &name_buf[..5] != b"defmt"
                    {
                        // Channel is not defmt — disable decoder for this channel
                        self.defmt = None;
                    }
                }
            }
        }

        let (buffer_ptr, buffer_size, read_offset) = match self.channel {
            Some(c) => c,
            None => return,
        };

        // Read the live write_offset from the control block
        // Channel 0 write_offset is at cb_addr + 24 (header) + 12 (offset within channel desc)
        let write_off_addr = cb_addr + 24 + 12;
        let mut wo_buf = [0u8; 4];
        if sys.read_memory(write_off_addr, &mut wo_buf) < 4 {
            return;
        }
        let write_offset = u32::from_le_bytes(wo_buf);

        if write_offset >= buffer_size {
            return; // Corrupted write_offset
        }
        if write_offset == read_offset {
            return; // No new data
        }

        // Read ring buffer
        let mut ring_buf = vec![0u8; buffer_size as usize];
        if sys.read_memory(buffer_ptr, &mut ring_buf) < buffer_size as usize {
            return;
        }

        // Build channel state for reading
        let ch = rtt::RttChannel {
            name_ptr: 0,
            buffer_ptr,
            buffer_size,
            write_offset,
            read_offset,
            flags: 0,
        };

        let mut out = vec![0u8; buffer_size as usize];
        let (n, new_read) = ch.read_from_buffer(&ring_buf, &mut out);

        if n > 0 {
            // Route data through defmt decoder if available, else raw text
            if let Some(ref mut defmt) = self.defmt {
                defmt.decode_and_print(&out[..n]);
            } else {
                let text = String::from_utf8_lossy(&out[..n]);
                eprint!("{}", text);
            }

            // Write back the new read_offset to emulator memory
            // Channel 0 read_offset is at cb_addr + 24 (header) + 16 (offset within channel desc)
            let read_off_addr = cb_addr + 24 + 16;
            sys.write_memory(read_off_addr, &new_read.to_le_bytes());

            // Update cached read offset
            self.channel = Some((buffer_ptr, buffer_size, new_read));
        }
    }
}

impl DefmtDecoder {
    /// Feed raw RTT bytes into the defmt stream decoder and print decoded frames.
    fn decode_and_print(&mut self, data: &[u8]) {
        use defmt_decoder::DecodeError;

        self.decoder.received(data);
        loop {
            match self.decoder.decode() {
                Ok(frame) => {
                    // Print location info if available
                    if let Some(ref locs) = self.locs
                        && let Some(loc) = locs.get(&frame.index())
                    {
                        eprintln!(
                            "{} {}:{}",
                            frame.display(false),
                            loc.file.display(),
                            loc.line
                        );
                    } else {
                        eprintln!("{}", frame.display(false));
                    }
                }
                Err(DecodeError::UnexpectedEof) => break, // Need more data
                Err(DecodeError::Malformed) => {
                    // rzcobs encoding can recover from malformed frames
                    // (skips to next zero byte). Raw encoding cannot.
                    if self._table.encoding().can_recover() {
                        continue; // Skip bad frame, try next
                    }
                    eprintln!("[defmt: unrecoverable malformed frame]");
                    break;
                }
            }
        }
    }
}
