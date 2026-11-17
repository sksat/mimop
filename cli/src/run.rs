use std::path::PathBuf;

use clap::Args;
use essiun_arduino_uno::ArduinoUnoSystem;
use essiun_circuit::graph::CircuitGraph;
use essiun_circuit::runtime::ExternalCircuit;
use essiun_core::board::BoardControl as BoardControlTrait;
use essiun_core::board::BoardSystem as BoardSystemTrait;
use essiun_core::board::Registers;
use essiun_core::board::{FaultPolicy, LockupReport};
use essiun_core::hex as ihex_parser;
use essiun_core::profile::ProfileCounters;
use essiun_core::time::Tick;
use essiun_rp_pico::PicoSystem;
use essiun_rp_pico2::Pico2System;
use essiun_rp2040::system::Rp2040System;
use essiun_xiao_rp2040::XiaoRp2040System;
use essiun_xiao_rp2350::XiaoRp2350System;

use crate::output;

/// Board selection for the emulator.
#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Board {
    // --- RP2040 ---
    /// Raspberry Pi Pico (RP2040)
    Pico,
    /// Seeeduino XIAO RP2040
    #[value(name = "xiao-rp2040")]
    XiaoRp2040,
    // --- RP2350 ---
    /// Raspberry Pi Pico 2 (RP2350)
    Pico2,
    /// Seeeduino XIAO RP2350
    #[value(name = "xiao-rp2350")]
    XiaoRp2350,
    // --- AVR ---
    /// Arduino UNO (ATmega328P)
    #[value(name = "arduino-uno")]
    ArduinoUno,
}

/// `--fault-policy` values (boards with architectural fault delivery,
/// currently the RP2350 boards).
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum FaultPolicyArg {
    /// Deliver faults to the firmware's handlers (UsageFault / BusFault /
    /// MemManage / HardFault / NMI); halt only on lockup.
    Deliver,
    /// Halt before delivering, reporting the raw CPU error.
    Halt,
}

impl From<FaultPolicyArg> for FaultPolicy {
    fn from(arg: FaultPolicyArg) -> Self {
        match arg {
            FaultPolicyArg::Deliver => FaultPolicy::Deliver,
            FaultPolicyArg::Halt => FaultPolicy::HaltBeforeDelivery,
        }
    }
}

#[derive(Args, Clone)]
pub struct RunArgs {
    /// Firmware file (ELF, raw binary, UF2, or Intel HEX)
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
    /// RP2040 boards only.
    #[arg(long)]
    pub gdb: Option<u16>,

    /// Enable RTT (Real-Time Transfer) output. Polls the RTT control block
    /// and prints data from up channel 0 to stderr.
    /// The control block address is read from the _SEGGER_RTT ELF symbol,
    /// or found by scanning SRAM if the symbol is not present.
    /// RP2040 boards only.
    #[arg(long)]
    pub rtt: bool,

    /// Start BMP remote server on the given port. probe-rs connects via:
    ///   probe-rs run --probe 1d50:6018:127.0.0.1:<PORT> firmware.elf
    /// RP2040 boards only.
    #[arg(long)]
    pub bmp: Option<u16>,

    /// CPU fault handling (RP2350 boards): `deliver` (default) vectors
    /// faults to the firmware's handlers and halts only on lockup; `halt`
    /// stops before delivery with the raw CPU error.
    #[arg(long, value_enum)]
    pub fault_policy: Option<FaultPolicyArg>,
}

pub fn parse_hex_u32(s: &str) -> Result<u32, String> {
    let s = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    u32::from_str_radix(s, 16).map_err(|e| format!("invalid hex value: {}", e))
}

#[allow(dead_code)]
pub fn parse_hex_u64(s: &str) -> Result<u64, String> {
    let s = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    u64::from_str_radix(s, 16).map_err(|e| format!("invalid hex value: {}", e))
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
    pub gpio_out: u64,
    pub gpio_oe: u64,
    pub halted: bool,
    pub halt_reason: Option<String>,
    pub final_tick: Tick,
    pub registers: Box<dyn Registers>,
    pub circuit_devices: Vec<CircuitDeviceInfo>,
    pub profile: ProfileCounters,
    /// Structured lockup report when the halt was a core lockup.
    pub lockup: Option<LockupReport>,
}

// --- CliBoard: CLI-local board abstraction ---

/// CLI-local board abstraction. Extends core BoardSystem + BoardControl
/// with CLI-specific capabilities. Default implementations handle the
/// common case (no circuit, no RP2040 SoC access).
///
/// Exposed as `pub(crate)` so `check.rs` can receive a `Box<dyn CliBoard>`
/// from [`execute`] and evaluate Phase S-3 assertions against the live
/// board after firmware execution.
pub(crate) trait CliBoard: BoardSystemTrait + BoardControlTrait {
    /// Execute one scheduler step. Returns the new tick if progress was made.
    ///
    /// Wraps `BoardSystem::step_one()`. Board trait impls already route
    /// through their circuit-propagating inherent methods, so no per-board
    /// override is needed.
    fn cli_step_one(&mut self) -> Option<Tick> {
        if BoardSystemTrait::step_one(self) {
            Some(BoardSystemTrait::current_tick(self))
        } else {
            None
        }
    }

    /// Run until the given tick limit (circuit propagation included via
    /// the board's `BoardSystem::run_until` impl).
    fn cli_run_until(&mut self, limit: Tick) {
        BoardSystemTrait::run_until(self, limit);
    }

    /// Optional: load external circuit. Default returns error.
    fn load_circuit(&mut self, _graph: &CircuitGraph) -> Result<(), String> {
        Err("circuit not supported for this board".into())
    }

    /// Optional: press a circuit button. Default returns error.
    fn press_button(&mut self, _idx: usize) -> Result<(), String> {
        Err("circuit not supported for this board".into())
    }

    /// Optional: get loaded circuit reference.
    fn circuit(&self) -> Option<&ExternalCircuit> {
        None
    }

    /// Optional: set GPIO input pins.
    fn set_gpio_input(&mut self, _value: u32) {}

    /// Optional: downcast to RP2040 SoC (immutable).
    fn as_rp2040(&self) -> Option<&Rp2040System> {
        None
    }

    /// Optional: take ownership of the RP2040 SoC (replacing it with a fresh one).
    /// Used by GDB/BMP server modes that need to own the SoC.
    fn take_rp2040_soc(&mut self) -> Option<Rp2040System> {
        None
    }

    /// Print a trace line after each step. Default is a no-op (trace not supported).
    fn print_trace_line(&self, _regs: bool) {}

    /// Load firmware from raw bytes. Board-specific format detection.
    fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String>;

    /// Profiling counters for the result summary. Boards that track
    /// profiling (RP2040) override this; others report empty counters.
    fn profile_counters(&self) -> ProfileCounters {
        ProfileCounters::default()
    }

    /// Collect final results after execution.
    ///
    /// Default builds the result from `BoardSystem` observation methods —
    /// boards only override `profile_counters` (the one field the trait
    /// cannot supply).
    fn collect_result(&mut self, circuit_devices: Vec<CircuitDeviceInfo>) -> RunResult {
        let gpio = BoardSystemTrait::gpio_output_state(self);
        RunResult {
            uart0_tx: BoardSystemTrait::drain_uart_tx(self, 0),
            uart1_tx: BoardSystemTrait::drain_uart_tx(self, 1),
            gpio_out: gpio.output,
            gpio_oe: gpio.output_enable,
            halted: BoardSystemTrait::is_halted(self),
            halt_reason: BoardSystemTrait::halt_reason(self).map(|s| s.to_string()),
            final_tick: BoardSystemTrait::current_tick(self),
            registers: BoardSystemTrait::cpu_registers(self),
            circuit_devices,
            profile: self.profile_counters(),
            lockup: BoardSystemTrait::lockup_report(self),
        }
    }
}

// --- CliBoard implementations ---

impl CliBoard for PicoSystem {
    fn load_circuit(&mut self, graph: &CircuitGraph) -> Result<(), String> {
        PicoSystem::load_circuit(self, graph).map_err(|e| format!("{:?}", e))
    }

    fn press_button(&mut self, idx: usize) -> Result<(), String> {
        PicoSystem::press_button(self, idx).map_err(|e| format!("{:?}", e))
    }

    fn circuit(&self) -> Option<&ExternalCircuit> {
        PicoSystem::circuit(self)
    }

    fn set_gpio_input(&mut self, value: u32) {
        PicoSystem::set_gpio_input(self, value);
    }

    fn as_rp2040(&self) -> Option<&Rp2040System> {
        Some(self.soc())
    }

    fn take_rp2040_soc(&mut self) -> Option<Rp2040System> {
        Some(std::mem::replace(self.soc_mut(), Rp2040System::new()))
    }

    fn print_trace_line(&self, regs: bool) {
        output::print_trace_line(self.soc(), regs);
    }

    fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String> {
        let firmware_path = args.firmware.to_string_lossy();
        let soc = self.soc_mut();
        if firmware_path.ends_with(".elf") || is_elf(data) {
            let result = soc.load_elf(data).map_err(|e| format!("{}", e))?;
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
        } else if firmware_path.ends_with(".uf2") || is_uf2(data) {
            load_uf2(soc, data, args)?;
        } else if firmware_path.ends_with(".hex") || is_ihex(data) {
            let bytes = load_ihex_rp2040(soc, data)?;
            // RP2040 ihex images typically don't carry a vector-table base, so
            // try the same heuristic as the (boot2-less) UF2 path.
            setup_cortex_m_reset(soc)?;
            if args.verbose {
                eprintln!("Intel HEX loaded: {} bytes", bytes);
            }
        } else if firmware_path.ends_with(".bin") || args.load_addr.is_some() {
            load_raw_bin(soc, data, args)?;
        } else if is_elf(data) {
            let result = soc.load_elf(data).map_err(|e| format!("{}", e))?;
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
        Ok(())
    }

    fn profile_counters(&self) -> ProfileCounters {
        self.soc().profile.clone()
    }
}

impl CliBoard for XiaoRp2040System {
    fn load_circuit(&mut self, graph: &CircuitGraph) -> Result<(), String> {
        XiaoRp2040System::load_circuit(self, graph).map_err(|e| format!("{:?}", e))
    }

    fn press_button(&mut self, idx: usize) -> Result<(), String> {
        XiaoRp2040System::press_button(self, idx).map_err(|e| format!("{:?}", e))
    }

    fn circuit(&self) -> Option<&ExternalCircuit> {
        XiaoRp2040System::circuit(self)
    }

    fn set_gpio_input(&mut self, value: u32) {
        XiaoRp2040System::set_gpio_input(self, value);
    }

    fn as_rp2040(&self) -> Option<&Rp2040System> {
        Some(self.soc())
    }

    fn take_rp2040_soc(&mut self) -> Option<Rp2040System> {
        Some(std::mem::replace(self.soc_mut(), Rp2040System::new()))
    }

    fn print_trace_line(&self, regs: bool) {
        output::print_trace_line(self.soc(), regs);
    }

    fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String> {
        let firmware_path = args.firmware.to_string_lossy();
        let soc = self.soc_mut();
        if firmware_path.ends_with(".elf") || is_elf(data) {
            let result = soc.load_elf(data).map_err(|e| format!("{}", e))?;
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
        } else if firmware_path.ends_with(".uf2") || is_uf2(data) {
            load_uf2(soc, data, args)?;
        } else if firmware_path.ends_with(".hex") || is_ihex(data) {
            let bytes = load_ihex_rp2040(soc, data)?;
            // RP2040 ihex images typically don't carry a vector-table base, so
            // try the same heuristic as the (boot2-less) UF2 path.
            setup_cortex_m_reset(soc)?;
            if args.verbose {
                eprintln!("Intel HEX loaded: {} bytes", bytes);
            }
        } else if firmware_path.ends_with(".bin") || args.load_addr.is_some() {
            load_raw_bin(soc, data, args)?;
        } else if is_elf(data) {
            let result = soc.load_elf(data).map_err(|e| format!("{}", e))?;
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
        Ok(())
    }

    fn profile_counters(&self) -> ProfileCounters {
        self.soc().profile.clone()
    }
}

impl CliBoard for Pico2System {
    fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String> {
        BoardSystemTrait::load_elf(self, data)
            .map_err(|e| format!("failed to load firmware: {}", e))?;
        if args.verbose {
            eprintln!("Pico 2 ELF loaded: {} bytes", data.len());
        }
        Ok(())
    }

    fn profile_counters(&self) -> ProfileCounters {
        // UI-4 follow-up: surface the RP2350 SoC's `ProfileCounters` so
        // `--features profile` lights up `--profile` output here too
        // (mirrors the RP2040 boards above).
        self.soc().profile.clone()
    }
}

impl CliBoard for XiaoRp2350System {
    fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String> {
        BoardSystemTrait::load_elf(self, data)
            .map_err(|e| format!("failed to load firmware: {}", e))?;
        if args.verbose {
            eprintln!("XIAO RP2350 ELF loaded: {} bytes", data.len());
        }
        Ok(())
    }

    fn profile_counters(&self) -> ProfileCounters {
        self.soc().profile.clone()
    }
}

impl CliBoard for ArduinoUnoSystem {
    fn print_trace_line(&self, regs: bool) {
        output::print_avr_trace_line(self.soc(), regs);
    }

    fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String> {
        let firmware_path = args.firmware.to_string_lossy();
        if firmware_path.ends_with(".bin") || args.load_addr.is_some() {
            // Raw binary: load directly into flash
            let addr = args.load_addr.unwrap_or(0) as usize;
            self.soc_mut().load_flash(addr, data);
            if args.verbose {
                eprintln!("Raw binary loaded: addr=0x{:04X} size={}", addr, data.len());
            }
        } else if firmware_path.ends_with(".hex") || is_ihex(data) {
            let bytes = load_ihex(self.soc_mut(), data)?;
            if args.verbose {
                eprintln!("Intel HEX loaded: {} bytes into flash", bytes);
            }
        } else {
            // ELF
            BoardSystemTrait::load_elf(self, data)
                .map_err(|e| format!("failed to load firmware: {}", e))?;
            if args.verbose {
                eprintln!("AVR ELF loaded: {} bytes", data.len());
            }
        }
        Ok(())
    }
}

/// Create a board system for the given board selection.
fn create_board(board: Board) -> Box<dyn CliBoard> {
    match board {
        Board::Pico => Box::new(PicoSystem::new()),
        Board::Pico2 => Box::new(Pico2System::new()),
        Board::XiaoRp2040 => Box::new(XiaoRp2040System::new()),
        Board::XiaoRp2350 => Box::new(XiaoRp2350System::new()),
        Board::ArduinoUno => Box::new(ArduinoUnoSystem::new()),
    }
}

/// Load firmware and execute, returning the result.
/// Execute firmware under the requested board profile.
///
/// Returns `(board, result)` where `board` is kept alive so callers
/// (notably `cmd_check` + the Phase S-3 assertion DSL) can evaluate
/// `AssertContext` queries against the live system after execution.
/// `cmd_run` discards the board.
pub fn execute(args: &RunArgs) -> Result<(Box<dyn CliBoard>, RunResult), String> {
    let data = std::fs::read(&args.firmware)
        .map_err(|e| format!("failed to read {}: {}", args.firmware.display(), e))?;

    let mut sys = create_board(args.board);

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
    if args.rtt && sys.as_rp2040().is_none() {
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

    // Load firmware (board-specific format detection). Fully qualified:
    // `BoardSystem::load_firmware` (1-arg, host-independent) also exists.
    CliBoard::load_firmware(&mut *sys, &data, args)?;

    // Fault policy after loading (a reload must not reset it; RP2350
    // boards keep it across `load_elf` anyway). Boards without fault
    // delivery reject an explicit choice rather than silently ignoring it.
    if let Some(policy) = args.fault_policy {
        BoardSystemTrait::set_fault_policy(sys.as_mut(), policy.into())
            .map_err(|e| format!("--fault-policy: {e}"))?;
    }

    // GDB server mode: if --gdb is specified, start GDB RSP server
    if let Some(gdb_port) = args.gdb {
        if sys.as_rp2040().is_none() {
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
        let loaded_soc = sys.take_rp2040_soc().unwrap();
        return run_gdb_server(loaded_soc, gdb_port);
    }

    // BMP remote server mode
    if let Some(bmp_port) = args.bmp {
        if sys.as_rp2040().is_none() {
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
        let loaded_soc = sys.take_rp2040_soc().unwrap();
        let final_soc = essiun_rp2040::bmp_server::run_bmp_server(loaded_soc, bmp_port)
            .map_err(|e| format!("BMP server error: {}", e))?;
        let result = RunResult {
            uart0_tx: Vec::new(),
            uart1_tx: Vec::new(),
            gpio_out: u64::from(final_soc.resolved_gpio.out()),
            gpio_oe: u64::from(final_soc.resolved_gpio.oe()),
            halted: final_soc.is_halted(),
            halt_reason: final_soc.halt_reason().map(|s| s.to_string()),
            final_tick: final_soc.current_tick,
            registers: final_soc.cpu_registers(),
            circuit_devices: Vec::new(),
            profile: final_soc.profile.clone(),
            lockup: None,
        };
        // BMP server mode returns the SoC to its own board wrapper; we
        // drop the cli board here and construct a fresh Pico wrapper
        // with the returned SoC for downstream assertion evaluation.
        let replaced = PicoSystem::from_soc(final_soc);
        return Ok((Box::new(replaced), result));
    }

    // Execute
    let trace = args.trace || args.trace_regs;
    let limit = Tick(args.timeout);

    // RTT reader — initialized if --rtt is set (already validated for RP2040 only)
    let mut rtt_reader = if args.rtt {
        if args.verbose {
            let sym_addr = RttReader::find_rtt_symbol(&data);
            if let Some(addr) = sym_addr {
                eprintln!("RTT: _SEGGER_RTT symbol at {:#010x}", addr);
            } else {
                eprintln!("RTT: no ELF symbol, will scan SRAM each poll");
            }
        }
        // UI-4.5 (c): take the SRAM window from the board's own RTT
        // capability instead of restating the RP2040 literals here. The
        // capability bundles the scan range with the memory accessor, so
        // the range can no longer drift away from the board that will be
        // polled. `scan_range` is `Copy`, so the `&mut sys` borrow ends on
        // this statement.
        //
        // `--rtt` is already gated to RP2040 boards above, so this is
        // `Some` in practice; the explicit error keeps the failure loud
        // (rather than a silently wrong window) if that gate ever moves.
        let scan_range = sys
            .rtt_capability()
            .map(|cap| cap.scan_range)
            .ok_or_else(|| {
                "--rtt requested but this board advertises no RTT capability".to_string()
            })?;
        let reader = RttReader::new(&data, scan_range.sram_base, scan_range.sram_size);
        if args.verbose && reader.defmt.is_some() {
            eprintln!("RTT: defmt decoder active");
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
        let mut last_rtt_tick = BoardSystemTrait::current_tick(sys.as_ref()).0;
        for _ in 0..steps {
            if BoardSystemTrait::is_halted(sys.as_ref()) {
                break;
            }
            if sys.cli_step_one().is_none() {
                break;
            }
            step_count += 1;
            if trace {
                sys.print_trace_line(args.trace_regs);
            }
            // Poll RTT at intervals
            if let Some(ref mut reader) = rtt_reader {
                let now = BoardSystemTrait::current_tick(sys.as_ref()).0;
                if now - last_rtt_tick >= RTT_POLL_TICKS || step_count == steps {
                    // `now` is read before acquiring the capability: the
                    // capability holds `sys` mutably for its whole scope,
                    // so any `&self` read must happen first (UI-4.5 (c)).
                    if let Some(cap) = sys.rtt_capability() {
                        reader.poll(cap.memory);
                    }
                    last_rtt_tick = now;
                }
            }
        }
    } else if trace {
        let mut last_rtt_tick = BoardSystemTrait::current_tick(sys.as_ref()).0;
        while BoardSystemTrait::current_tick(sys.as_ref()) < limit
            && !BoardSystemTrait::is_halted(sys.as_ref())
        {
            if sys.cli_step_one().is_none() {
                break;
            }
            sys.print_trace_line(args.trace_regs);
            let current = BoardSystemTrait::current_tick(sys.as_ref());
            // Tick check first, capability last: `rtt_capability()` takes
            // `&mut sys` and holds it for the rest of the let-chain.
            if let Some(ref mut reader) = rtt_reader
                && current.0 - last_rtt_tick >= RTT_POLL_TICKS
                && let Some(cap) = sys.rtt_capability()
            {
                reader.poll(cap.memory);
                last_rtt_tick = current.0;
            }
        }
    } else if rtt_reader.is_some() {
        // RTT-only mode: run in batches, poll RTT between batches
        while BoardSystemTrait::current_tick(sys.as_ref()) < limit
            && !BoardSystemTrait::is_halted(sys.as_ref())
        {
            let batch_end = std::cmp::min(
                Tick(BoardSystemTrait::current_tick(sys.as_ref()).0 + RTT_POLL_TICKS),
                limit,
            );
            sys.cli_run_until(batch_end);

            if let Some(ref mut reader) = rtt_reader
                && let Some(cap) = sys.rtt_capability()
            {
                reader.poll(cap.memory);
            }
        }
    } else {
        sys.cli_run_until(limit);
    }

    // Final RTT poll to flush any remaining data
    if let Some(ref mut reader) = rtt_reader
        && let Some(cap) = sys.rtt_capability()
    {
        reader.poll(cap.memory);
    }

    // Collect circuit device states
    let circuit_devices = collect_circuit_devices(sys.as_ref(), circuit_graph.as_ref());

    // Collect results via board-specific method
    let result = sys.collect_result(circuit_devices);

    Ok((sys, result))
}

fn collect_circuit_devices(
    sys: &dyn CliBoard,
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

/// Parse Intel HEX text and dispatch each data block via `write_block`.
/// Returns the parsed [`ihex_parser::HexImage`] on success, so callers can
/// inspect start-address records and the total byte count.
fn parse_ihex_with<F>(data: &[u8], mut write_block: F) -> Result<ihex_parser::HexImage, String>
where
    F: FnMut(u32, &[u8]) -> Result<(), String>,
{
    let text =
        std::str::from_utf8(data).map_err(|e| format!("HEX file is not valid UTF-8: {}", e))?;
    let image = ihex_parser::parse(text).map_err(|e| format!("HEX parse error: {}", e))?;
    for block in &image.blocks {
        write_block(block.address, &block.bytes)?;
    }
    Ok(image)
}

/// Load Intel HEX data into AVR flash. Returns total bytes loaded.
fn load_ihex(
    sys: &mut essiun_atmega328p::system::Atmega328pSystem,
    data: &[u8],
) -> Result<usize, String> {
    let image = parse_ihex_with(data, |addr, bytes| {
        sys.load_flash(addr as usize, bytes);
        Ok(())
    })?;
    // AVR starts at reset vector (flash 0x0000).
    sys.cpu.pc = 0;
    Ok(image.total_bytes())
}

/// Load Intel HEX data into the RP2040 address space (XIP / SRAM / ROM).
/// Mirrors `load_uf2` for the small number of toolchains that emit hex for
/// Cortex-M targets (e.g. arm-none-eabi-objcopy -O ihex). Returns total bytes.
fn load_ihex_rp2040(sys: &mut Rp2040System, data: &[u8]) -> Result<usize, String> {
    let image = parse_ihex_with(data, |addr, bytes| load_bytes_to_bus(sys, addr, bytes))?;
    Ok(image.total_bytes())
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
        Ok((_board, result)) => {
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
                if !cfg!(feature = "profile") {
                    eprintln!(
                        "note: built without the `profile` feature — counters are all zero. \
                         Rebuild with `--features profile` for real counts."
                    );
                }
                eprintln!("{}", result.profile);
            }

            if result.halted {
                if let Some(reason) = &result.halt_reason {
                    eprintln!("HALTED: {}", reason);
                }
                output::print_lockup(&result);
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

fn run_gdb_server(sys: Rp2040System, port: u16) -> Result<(Box<dyn CliBoard>, RunResult), String> {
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
            let result = RunResult {
                uart0_tx: Vec::new(),
                uart1_tx: Vec::new(),
                gpio_out: u64::from(soc.resolved_gpio.out()),
                gpio_oe: u64::from(soc.resolved_gpio.oe()),
                halted: soc.is_halted(),
                halt_reason: soc.halt_reason().map(|s| s.to_string()),
                final_tick: soc.current_tick,
                registers: soc.cpu_registers(),
                circuit_devices: Vec::new(),
                profile: soc.profile.clone(),
                lockup: None,
            };
            let board = Box::new(PicoSystem::from_soc(target.sys));
            Ok((board, result))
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
    poller: essiun_core::rtt_poller::RttPoller,
    /// defmt stream decoder (None if ELF has no defmt metadata).
    defmt: Option<essiun_core::defmt_bridge::DefmtDecoder>,
}

impl RttReader {
    /// Create a new RTT reader. Tries to find _SEGGER_RTT from ELF symbols.
    /// If the ELF contains defmt metadata, also creates a defmt decoder.
    ///
    /// UI-4.5: `sram_base` / `sram_size` parameterise the SRAM range the
    /// poller walks during no-symbol scans and validates buffer pointers
    /// against. UI-4.5 (c): the caller sources them from
    /// `BoardSystem::rtt_capability`, so the window always matches the
    /// board being polled (RP2040 264 KB today; RP2350 520 KB once
    /// `--rtt` is un-gated for those boards).
    fn new(elf_data: &[u8], sram_base: u32, sram_size: u32) -> Self {
        let symbol_addr = Self::find_rtt_symbol(elf_data);
        let defmt = essiun_core::defmt_bridge::DefmtDecoder::from_elf(elf_data);
        let config = essiun_core::rtt_poller::RttPollerConfig {
            symbol_addr,
            sram_base,
            sram_size,
        };
        RttReader {
            poller: essiun_core::rtt_poller::RttPoller::with_config(config),
            defmt,
        }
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

    /// Poll RTT: read control block, extract data, decode and print.
    fn poll(&mut self, mem: &mut dyn essiun_core::rtt_poller::RttMemory) {
        if let Some((data, is_defmt)) = self.poller.poll(mem) {
            if is_defmt && let Some(ref mut defmt) = self.defmt {
                for line in defmt.decode(&data) {
                    eprintln!("{}", line);
                }
                return;
            }
            // Raw text fallback
            let text = String::from_utf8_lossy(&data);
            eprint!("{}", text);
        }
    }
}
