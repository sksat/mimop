mod debug;
use debug::run_gdb_server;
use std::path::PathBuf;

use crate::limit::{Limit, position};
use clap::{Args, ValueEnum};
use mimop_arduino_uno::ArduinoUnoSystem;
use mimop_blue_pill::BluePillSystem;
use mimop_components::gpio::graph::CircuitGraph;
use mimop_components::gpio::runtime::ExternalCircuit;
use mimop_core::board::BoardControl as BoardControlTrait;
use mimop_core::board::BoardSystem as BoardSystemTrait;
use mimop_core::board::Registers;
use mimop_core::board::{FaultPolicy, LockupReport, MmioPolicy, OpLimitPolicy};
use mimop_core::board_io::{BoardInput, BoardSignals};
use mimop_core::hex as ihex_parser;
use mimop_core::profile::ProfileCounters;
use mimop_core::state::SaveState;
use mimop_core::time::Tick;
use mimop_coverage::{Collector, FirmwareInfo, folded, json, lcov, report};
use mimop_nucleo_f411re::NucleoF411reSystem;
use mimop_nucleo_f446re::NucleoF446reSystem;
use mimop_nucleo_g071rb::NucleoG071rbSystem;
use mimop_nucleo_h743zi2::NucleoH743zi2System;
use mimop_nucleo_h753zi::NucleoH753ziSystem;
use mimop_nucleo_l476rg::NucleoL476rgSystem;
use mimop_pico::PicoSystem;
use mimop_pico2::Pico2System;
use mimop_record::input::{Action, At, InputEvent, InputScript, Level, PinRef};
use mimop_record::replay::{InputSchedule, apply};
use mimop_record::session::{Session, SessionOptions};
use mimop_record::vcd::reader::VcdCapture;
use mimop_record::{signal, stimulus};
use mimop_rp2040::bootrom::{BootMode, BootRom, BootRomError, ROM_SIZE};
use mimop_rp2040::system::Rp2040System;
use mimop_rp2350::bootrom::{
    BootMode as Rp2350BootMode, BootRom as Rp2350BootRom, BootRomError as Rp2350BootRomError,
    ROM_SIZE as RP2350_ROM_SIZE,
};
use mimop_xiao_ch32x035::XiaoCh32x035System;
use mimop_xiao_rp2040::XiaoRp2040System;
use mimop_xiao_rp2350::XiaoRp2350System;

use crate::errata_cmd::{self, VariantArgs};
use crate::output;
use crate::rtt_reader::RttReader;

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum StLinkMco {
    On,
    Off,
}

impl Board {
    pub(crate) fn mco_enabled(self, setting: Option<StLinkMco>) -> Result<bool, String> {
        if setting.is_some()
            && !matches!(
                self,
                Self::NucleoF411re
                    | Self::NucleoF446re
                    | Self::NucleoL476rg
                    | Self::NucleoH743zi2
                    | Self::NucleoH753zi
            )
        {
            return Err("--st-link-mco requires nucleo-f411re, nucleo-f446re, nucleo-l476rg, nucleo-h743zi2 or nucleo-h753zi".into());
        }
        Ok(!matches!(setting, Some(StLinkMco::Off)))
    }
}

/// Board selection for the emulator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Board {
    #[value(name = "nrf52840-dk")]
    Nrf52840Dk,
    #[value(name = "xiao-nrf52840")]
    XiaoNrf52840,
    /// Raspberry Pi Pico (RP2040)
    Pico,
    /// Seeeduino XIAO RP2040
    #[value(name = "xiao-rp2040")]
    XiaoRp2040,
    /// Raspberry Pi Pico 2 (RP2350)
    Pico2,
    /// Seeeduino XIAO RP2350
    #[value(name = "xiao-rp2350")]
    XiaoRp2350,
    /// Arduino UNO (ATmega328P)
    #[value(name = "arduino-uno")]
    ArduinoUno,
    /// ST Nucleo-F411RE (STM32F411RE)
    #[value(name = "nucleo-f411re")]
    NucleoF411re,
    /// ST Nucleo-F446RE (STM32F446RE)
    #[value(name = "nucleo-f446re")]
    NucleoF446re,
    /// ST Nucleo-H743ZI2 (STM32H743ZI)
    #[value(name = "nucleo-h743zi2")]
    NucleoH743zi2,
    /// ST Nucleo-H753ZI (STM32H753ZI)
    #[value(name = "nucleo-h753zi")]
    NucleoH753zi,
    /// ST Nucleo-G071RB (STM32G071RB)
    #[value(name = "nucleo-g071rb")]
    NucleoG071rb,
    /// ST Nucleo-L476RG (STM32L476RG)
    #[value(name = "nucleo-l476rg")]
    NucleoL476rg,
    /// Blue Pill (STM32F103C8)
    #[value(name = "blue-pill", alias = "bluepill")]
    BluePill,
    /// Seeed Studio XIAO CH32X035 (QingKe V4C)
    #[value(name = "xiao-ch32x035")]
    XiaoCh32x035,
}

fn board_id(board: Board) -> &'static str {
    match board {
        Board::Pico => "rp-pico",
        Board::XiaoRp2040 => "xiao-rp2040",
        Board::Pico2 => "rp-pico2",
        Board::XiaoRp2350 => "xiao-rp2350",
        Board::ArduinoUno => "arduino-uno",
        Board::NucleoF411re => "nucleo-f411re",
        Board::NucleoF446re => "nucleo-f446re",
        Board::NucleoH743zi2 => "nucleo-h743zi2",
        Board::NucleoH753zi => "nucleo-h753zi",
        Board::NucleoG071rb => "nucleo-g071rb",
        Board::NucleoL476rg => "nucleo-l476rg",
        Board::Nrf52840Dk => "nrf52840-dk",
        Board::XiaoNrf52840 => "xiao-nrf52840",
        Board::XiaoCh32x035 => "xiao-ch32x035",
        Board::BluePill => "blue-pill",
    }
}

/// RP2040 and RP2350 startup path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum BootArg {
    #[default]
    Direct,
    RomFlash,
}

/// `--fault-policy` values (boards with architectural fault delivery:
/// the RP2040 and RP2350 boards).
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

/// Handling for CPU accesses to real but unmodelled peripheral slaves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum MmioPolicyArg {
    Strict,
    Lenient,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum OpLimitPolicyArg {
    Strict,
    Warn,
}
impl From<OpLimitPolicyArg> for OpLimitPolicy {
    fn from(arg: OpLimitPolicyArg) -> Self {
        match arg {
            OpLimitPolicyArg::Strict => Self::Strict,
            OpLimitPolicyArg::Warn => Self::Warn,
        }
    }
}

impl From<MmioPolicyArg> for MmioPolicy {
    fn from(arg: MmioPolicyArg) -> Self {
        match arg {
            MmioPolicyArg::Strict => MmioPolicy::Strict,
            MmioPolicyArg::Lenient => MmioPolicy::Lenient,
        }
    }
}

#[derive(Args, Clone)]
pub struct RunArgs {
    /// Firmware (ELF, raw binary, UF2, or Intel HEX), project directory, or mimop.toml (default: ./mimop.toml)
    #[arg(conflicts_with = "load_state")]
    pub firmware: Option<PathBuf>,

    /// Save board state to FILE when execution stops (RomFlash stores a ROM SHA-256, not ROM bytes)
    #[arg(long, value_name = "FILE")]
    pub save_state: Option<PathBuf>,

    /// Stop and save at the first step boundary at or after a duration (200ms) or absolute position (100tick)
    #[arg(long, requires = "save_state", value_name = "TIME|Ntick")]
    pub save_state_at: Option<Limit>,

    /// Restore board state from FILE instead of loading firmware
    #[arg(long, value_name = "FILE")]
    pub load_state: Option<PathBuf>,

    /// Write the visible ST7789 screen at the end of the run.
    #[arg(long, value_name = "FILE.png")]
    pub screenshot: Option<PathBuf>,

    /// Attach a button, joystick, SPI chip or I2C chip by pin (repeatable).
    /// Examples include button,pin=GP6,name=A and 24c02@0x50,scl=PB8,sda=PB9.
    /// Add spi=N or i2c=N for ambiguous pins. Saved states include the wiring.
    #[arg(
        long,
        value_name = "SPEC",
        conflicts_with = "load_state",
        value_parser = clap::value_parser!(mimop_components::component::ComponentSpec)
    )]
    pub component: Vec<mimop_components::component::ComponentSpec>,
    #[arg(skip)]
    pub project_ids: Vec<String>,
    /// Name and drawing positions of the project, for browsers.
    #[arg(skip)]
    pub project_view: Option<(
        String,
        std::collections::BTreeMap<String, mimop::project::Position>,
    )>,

    /// Board to emulate
    #[arg(long, value_enum)]
    pub board: Option<Board>,

    /// Arduino UNO low fuse byte (0xNN, active low)
    #[arg(long, value_parser=parse_fuse, conflicts_with="load_state")]
    pub lfuse: Option<u8>,

    /// Arduino UNO high fuse byte (0xNN, active low)
    #[arg(long, value_parser=parse_fuse, conflicts_with="load_state")]
    pub hfuse: Option<u8>,

    /// Arduino UNO extended fuse byte (0xNN, active low)
    #[arg(long, value_parser=parse_fuse, conflicts_with="load_state")]
    pub efuse: Option<u8>,

    /// Arduino UNO lock bits byte (0xNN, active low)
    #[arg(long, value_parser=parse_fuse, conflicts_with="load_state")]
    pub lock_bits: Option<u8>,

    /// ST-LINK 8 MHz HSE input (default on; a restored state keeps its saved wiring)
    #[arg(long, value_enum, conflicts_with = "load_state")]
    pub st_link_mco: Option<StLinkMco>,

    /// Startup path (default: direct ELF load).
    #[arg(long, value_enum, conflicts_with = "load_state")]
    pub boot: Option<BootArg>,

    /// RP2040 or RP2350 mask ROM image; required to restore a matching RomFlash state.
    #[arg(long)]
    pub bootrom: Option<PathBuf>,

    #[command(flatten)]
    pub variant: VariantArgs,

    /// Stop after N scheduler steps
    #[arg(long)]
    pub steps: Option<u64>,

    /// When to end the run: virtual time since the start or the restore, for example 200ms or 1.5s,
    /// or clock cycles since reset, for example 100000tick.
    /// Default: 100000 cycles, 10s with semihosting or a scenario, no end with --web.
    #[arg(long, value_name = "TIME|Ntick", conflicts_with = "gdb")]
    pub timeout: Option<Limit>,

    /// Serve the running board in a browser (default 127.0.0.1:0).
    #[arg(long,require_equals=true,num_args=0..=1,default_missing_value="127.0.0.1:0",value_name="ADDR:PORT",conflicts_with_all=["gdb","bmp","semihosting"])]
    pub web: Option<std::net::SocketAddr>,
    #[arg(long, hide = true, requires = "web", value_name = "DIR")]
    pub web_root: Option<PathBuf>,

    /// Virtual time per wall-clock time: 1 is real time, max does not wait (default: 1 with --web or a pty or tcp --uart, else max)
    #[arg(long, value_name = "FACTOR|max")]
    pub speed: Option<crate::pace::Speed>,

    /// Connect a UART to another program, raw bytes in both directions (repeatable):
    /// 0=pty (a new pseudo-terminal), 0=pty:LINK (with a symlink to it), 0=tcp:5000 (a server on
    /// 127.0.0.1; 0 picks a port), or 0=file:PATH (output only, also next to a pty or tcp).
    /// The firmware starts when every peer is connected; append ,nowait to start at once.
    /// Without --timeout, a run with a pty or tcp ends on Ctrl-C.
    #[arg(long, value_name = "PORT=ENDPOINT")]
    pub uart: Vec<crate::serial_link::Spec>,
    /// Plug in the first USB CDC ACM port. Use pty[:LINK], tcp:PORT or file:PATH, with the same waiting rules as --uart.
    #[arg(long,value_name="ENDPOINT",value_parser=crate::serial_link::Spec::usb)]
    pub usb: Option<crate::serial_link::Spec>,

    /// Run a TypeScript scenario
    #[cfg(feature = "scenario")]
    #[arg(long)]
    pub scenario: Option<PathBuf>,
    /// Deterministic scenario seed
    #[cfg(feature = "scenario")]
    #[arg(long)]
    pub seed: Option<u64>,
    /// Write the scenario outcome as JSON
    #[cfg(feature = "scenario")]
    #[arg(long)]
    pub scenario_report: Option<PathBuf>,

    /// Print PC after each step
    #[arg(long)]
    pub trace: bool,

    /// Print full register dump after each step (implies --trace)
    #[arg(long)]
    pub trace_regs: bool,

    /// Print ELF load info and final state summary
    #[arg(long, short)]
    pub verbose: bool,

    #[command(flatten)]
    pub ethernet: crate::ethernet_cmd::EthernetArgs,

    /// Set initial GPIO input pins (hex value)
    #[arg(long, value_parser = parse_hex_u32)]
    pub gpio_in: Option<u32>,

    /// Record selected board signals as VCD.
    #[arg(long)]
    pub vcd: Option<PathBuf>,
    /// Signal selection (default: all pads and UART lines).
    #[arg(long)]
    pub vcd_signals: Option<String>,
    /// Input script (.toml or .json); repeat in source order. A UART event's
    /// explicit baud persists for later events on that port.
    /// On nucleo-h743zi2 and nucleo-h753zi, adc accepts channels 2–19 and 22–31.
    /// 2–19 follow ADC1, 22–29 select ADC3 inputs 2–9, and 30/31 select PF13/PF14.
    #[arg(long = "input")]
    pub input: Vec<PathBuf>,
    /// VCD input stimulus; repeat in source order.
    #[arg(long)]
    pub stimulus: Vec<PathBuf>,
    /// Map a stimulus signal to a pin or uartN@baud.
    #[arg(long = "stimulus-map")]
    pub stimulus_map: Vec<String>,
    /// Save applied inputs as a replayable script.
    #[arg(long)]
    pub record_input: Option<PathBuf>,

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

    /// Write source coverage as lcov (requires ELF with DWARF)
    #[arg(long, value_name = "FILE")]
    pub coverage: Option<PathBuf>,

    /// Write instruction coverage as JSON (requires ELF)
    #[arg(long, value_name = "FILE")]
    pub coverage_json: Option<PathBuf>,

    /// Remove PREFIX from lcov source paths
    #[arg(long, value_name = "PREFIX", requires = "coverage")]
    pub coverage_strip_prefix: Option<String>,

    /// Write virtual-tick folded stacks (requires ELF)
    #[arg(long, value_name = "FILE")]
    pub profile_folded: Option<PathBuf>,

    /// Write virtual-tick flat profile JSON (requires ELF)
    #[arg(long, value_name = "FILE")]
    pub profile_json: Option<PathBuf>,

    /// Print the N functions with the most exclusive virtual ticks per core (requires ELF)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub profile_top: Option<u32>,

    /// Start GDB RSP server on the given port (e.g. --gdb 1234).
    /// The emulator will wait for a GDB connection before executing.
    /// Supported on pico, xiao-rp2040, blue-pill, nucleo-f411re, nucleo-f446re, nucleo-l476rg, nucleo-g071rb, nucleo-h743zi2 and nucleo-h753zi.
    #[arg(long)]
    pub gdb: Option<u16>,

    /// Enable RTT (Real-Time Transfer) output. Polls the RTT control block
    /// and prints data from up channel 0 to stderr.
    /// The control block address is read from the _SEGGER_RTT ELF symbol,
    /// or found by scanning SRAM if the symbol is not present.
    /// Supported on every board except arduino-uno.
    #[arg(long)]
    pub rtt: bool,

    /// Enable Arm semihosting. Firmware exit stops cleanly; incompatible with debugger, tracing, steps, VCD and input replay.
    #[arg(long)]
    pub semihosting: bool,

    /// Start BMP remote server on the given port. probe-rs connects via:
    ///   probe-rs run --probe 1d50:6018:127.0.0.1:<PORT> firmware.elf
    /// Supported on pico, xiao-rp2040, blue-pill, nucleo-g071rb, nucleo-f411re, nucleo-f446re, nucleo-l476rg, nucleo-h743zi2 and nucleo-h753zi.
    #[arg(long)]
    pub bmp: Option<u16>,

    /// Accept successive BMP clients and run between connections up to --timeout.
    /// The server stays available until killed, with no final summary.
    #[arg(long, requires = "bmp")]
    pub bmp_keep_alive: bool,

    /// CPU fault handling (RP2040 and RP2350 boards): `deliver` (default) vectors
    /// faults to the firmware's handlers and halts only on lockup; `halt`
    /// stops before delivery with the raw CPU error.
    #[arg(long, value_enum)]
    pub fault_policy: Option<FaultPolicyArg>,

    /// Unmodelled peripheral MMIO handling: `strict` (default) halts on an
    /// unmapped access; `lenient` treats real peripheral slaves as registers.
    #[arg(long, value_enum)]
    pub mmio: Option<MmioPolicyArg>,
    /// Documented operating-condition checks: `warn` (default) continues, `strict` halts.
    #[arg(long, value_enum)]
    pub op_limits: Option<OpLimitPolicyArg>,
}

fn parse_fuse(s: &str) -> Result<u8, String> {
    s.strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .filter(|v| v.len() == 2 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        .and_then(|v| u8::from_str_radix(v, 16).ok())
        .ok_or_else(|| "expected a byte in 0xNN format".into())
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
    pub uart_counts: [usize; 2],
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

/// CLI-local board abstraction. Extends core BoardSystem + BoardControl
/// with CLI-specific capabilities. Default implementations handle the
/// common case (no circuit, no RP2040 SoC access).
///
/// Exposed as `pub(crate)` so `check.rs` can receive a `Box<dyn CliBoard>`
/// from [`execute`] and evaluate assertions against the live
/// board after firmware execution.
fn describe_leniencies(items: impl IntoIterator<Item = &'static str>) -> Vec<&'static str> {
    items.into_iter().collect()
}

pub(crate) trait CliBoard:
    BoardSystemTrait + BoardControlTrait + BoardInput + BoardSignals + SaveState
{
    fn enable_led_events(&mut self) {}
    fn idle_deadline(&self) -> Option<u64> {
        None
    }
    fn last_watchdog_reset(&self) -> Option<(&'static str, Tick)> {
        None
    }
    /// A halted CPU cannot advance timed UART frames; make queued output visible.
    fn flush_uart_on_halt(&mut self) {}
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

    fn set_rp2040_boot_mode(&mut self, _mode: BootMode) -> Result<(), String> {
        Err("--boot rom-flash is not supported for this board".into())
    }

    fn set_rp2350_boot_mode(&mut self, _mode: Rp2350BootMode) -> Result<(), String> {
        Err("--boot rom-flash is not supported for this board".into())
    }

    fn as_rp2350(&self) -> Option<&mimop_rp2350::system::Rp2350System> {
        None
    }

    /// Optional: downcast to RP2040 SoC (immutable).
    fn as_rp2040(&self) -> Option<&Rp2040System> {
        None
    }

    fn leniencies(&self) -> Vec<&'static str> {
        Vec::new()
    }

    fn gdb_session(&mut self, _endpoint: debug::Endpoint<'_>) -> Result<(), String> {
        Err("--gdb is only supported on pico, xiao-rp2040, blue-pill, nucleo-f411re, nucleo-f446re, nucleo-l476rg, nucleo-g071rb, nucleo-h743zi2 and nucleo-h753zi".into())
    }

    fn bmp_session(
        &mut self,
        _endpoint: debug::Endpoint<'_>,
        _keep_alive: bool,
        _until: Limit,
    ) -> Result<(), String> {
        Err("--bmp is only supported on pico, xiao-rp2040, blue-pill, nucleo-g071rb, nucleo-f411re, nucleo-f446re, nucleo-l476rg, nucleo-h743zi2 and nucleo-h753zi".into())
    }

    /// Print a trace line after each step. Default is a no-op (trace not supported).
    fn print_trace_line(&self, _regs: bool) {}

    /// Load firmware from raw bytes. Board-specific format detection.
    fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String>;

    fn save_board_state(&self) -> Result<Vec<u8>, String> {
        self.save_state().map_err(|e| e.to_string())
    }
    fn restore_board_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.restore_state(bytes).map_err(|e| e.to_string())
    }
    fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>);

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
    fn collect_result(
        &mut self,
        circuit_devices: Vec<CircuitDeviceInfo>,
        uart_tx: [Vec<u8>; 8],
    ) -> RunResult {
        let gpio = BoardSystemTrait::gpio_output_state(self);
        RunResult {
            uart0_tx: uart_tx[0].clone(),
            uart_counts: [uart_tx[0].len(), uart_tx[1].len()],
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

macro_rules! nrf_cli_board {
    ($board:ty) => {
        impl CliBoard for $board {
            fn idle_deadline(&self) -> Option<u64> {
                <$board>::idle_deadline(self)
            }
            fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
                self.firmware_fingerprint = fingerprint
            }
            fn enable_led_events(&mut self) {
                self.observe_leds(|tick, name, on| {
                    eprintln!("tick {tick} {name} {}", if on { "on" } else { "off" })
                })
            }
            fn load_firmware(&mut self, data: &[u8], _: &RunArgs) -> Result<(), String> {
                if !is_elf(data) {
                    return Err("nRF52840 currently accepts ELF firmware only".into());
                }
                BoardSystemTrait::load_elf(self, data)?;
                Ok(())
            }
        }
    };
}
nrf_cli_board!(mimop_nrf52840_dk::Dk);
nrf_cli_board!(mimop_xiao_nrf52840::Xiao);

impl CliBoard for PicoSystem {
    fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        PicoSystem::set_firmware_fingerprint(self, fingerprint);
    }

    fn set_rp2040_boot_mode(&mut self, mode: BootMode) -> Result<(), String> {
        self.soc_mut().set_boot_mode(mode)
    }
    fn leniencies(&self) -> Vec<&'static str> {
        describe_leniencies(
            self.soc()
                .leniencies()
                .into_iter()
                .map(|item| item.description()),
        )
    }
    fn load_circuit(&mut self, graph: &CircuitGraph) -> Result<(), String> {
        PicoSystem::load_circuit(self, graph).map_err(|e| format!("{:?}", e))
    }

    fn press_button(&mut self, idx: usize) -> Result<(), String> {
        PicoSystem::press_button(self, idx).map_err(|e| format!("{:?}", e))
    }

    fn circuit(&self) -> Option<&ExternalCircuit> {
        PicoSystem::circuit(self)
    }

    fn as_rp2040(&self) -> Option<&Rp2040System> {
        Some(self.soc())
    }

    fn gdb_session(&mut self, endpoint: debug::Endpoint<'_>) -> Result<(), String> {
        run_gdb_server(self.soc_mut(), Rp2040System::new, endpoint)
    }
    fn bmp_session(
        &mut self,
        endpoint: debug::Endpoint<'_>,
        keep_alive: bool,
        until: Limit,
    ) -> Result<(), String> {
        let loaded = std::mem::replace(self.soc_mut(), Rp2040System::new());
        *self.soc_mut() = debug::listen_bmp(
            mimop_rp2040::bmp_server::Target::new(
                loaded,
                keep_alive,
                until.due(&mimop_record::time::Timeline::new(0, self.sys_clk_hz())),
            ),
            endpoint,
            keep_alive,
        )?
        .into_system();
        Ok(())
    }

    fn print_trace_line(&self, regs: bool) {
        output::print_trace_line(self.soc(), regs);
    }

    fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String> {
        let firmware_file = args.firmware.as_ref().ok_or("firmware file is required")?;
        let firmware_path = firmware_file.to_string_lossy();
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
            // ihex carries no vector-table base; guess it as for UF2.
            if matches!(soc.boot_mode(), BootMode::DirectElf) {
                setup_cortex_m_reset(soc)?;
            }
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
                firmware_file.display()
            ));
        }
        Ok(())
    }

    fn profile_counters(&self) -> ProfileCounters {
        self.soc().profile.clone()
    }
}

impl CliBoard for XiaoRp2040System {
    fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        XiaoRp2040System::set_firmware_fingerprint(self, fingerprint);
    }

    fn set_rp2040_boot_mode(&mut self, mode: BootMode) -> Result<(), String> {
        self.soc_mut().set_boot_mode(mode)
    }
    fn leniencies(&self) -> Vec<&'static str> {
        describe_leniencies(
            self.soc()
                .leniencies()
                .into_iter()
                .map(|item| item.description()),
        )
    }
    fn load_circuit(&mut self, graph: &CircuitGraph) -> Result<(), String> {
        XiaoRp2040System::load_circuit(self, graph).map_err(|e| format!("{:?}", e))
    }

    fn press_button(&mut self, idx: usize) -> Result<(), String> {
        XiaoRp2040System::press_button(self, idx).map_err(|e| format!("{:?}", e))
    }

    fn circuit(&self) -> Option<&ExternalCircuit> {
        XiaoRp2040System::circuit(self)
    }

    fn as_rp2040(&self) -> Option<&Rp2040System> {
        Some(self.soc())
    }

    fn gdb_session(&mut self, endpoint: debug::Endpoint<'_>) -> Result<(), String> {
        run_gdb_server(self.soc_mut(), Rp2040System::new, endpoint)
    }
    fn bmp_session(
        &mut self,
        endpoint: debug::Endpoint<'_>,
        keep_alive: bool,
        until: Limit,
    ) -> Result<(), String> {
        let loaded = std::mem::replace(self.soc_mut(), Rp2040System::new());
        *self.soc_mut() = debug::listen_bmp(
            mimop_rp2040::bmp_server::Target::new(
                loaded,
                keep_alive,
                until.due(&mimop_record::time::Timeline::new(0, self.sys_clk_hz())),
            ),
            endpoint,
            keep_alive,
        )?
        .into_system();
        Ok(())
    }

    fn print_trace_line(&self, regs: bool) {
        output::print_trace_line(self.soc(), regs);
    }

    fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String> {
        let firmware_file = args.firmware.as_ref().ok_or("firmware file is required")?;
        let firmware_path = firmware_file.to_string_lossy();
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
            // ihex carries no vector-table base; guess it as for UF2.
            if matches!(soc.boot_mode(), BootMode::DirectElf) {
                setup_cortex_m_reset(soc)?;
            }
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
                firmware_file.display()
            ));
        }
        Ok(())
    }

    fn profile_counters(&self) -> ProfileCounters {
        self.soc().profile.clone()
    }
}

impl CliBoard for Pico2System {
    fn set_rp2350_boot_mode(&mut self, mode: Rp2350BootMode) -> Result<(), String> {
        self.soc_mut().set_boot_mode(mode)
    }
    fn as_rp2350(&self) -> Option<&mimop_rp2350::system::Rp2350System> {
        Some(self.soc())
    }
    fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        Pico2System::set_firmware_fingerprint(self, fingerprint);
    }
    fn flush_uart_on_halt(&mut self) {
        self.soc_mut().periph.uart0.write(0x30, 0);
        self.soc_mut().periph.uart1.write(0x30, 0);
    }
    fn leniencies(&self) -> Vec<&'static str> {
        describe_leniencies(
            self.soc()
                .leniencies()
                .into_iter()
                .map(|item| item.description()),
        )
    }

    fn print_trace_line(&self, regs: bool) {
        output::print_rp2350_trace_line(self.soc(), regs);
    }
    fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String> {
        if matches!(self.soc().boot_mode(), Rp2350BootMode::RomFlash(_)) {
            return load_rp2350_rom_flash(self.soc_mut(), data, args);
        }
        BoardSystemTrait::load_elf(self, data)
            .map_err(|e| format!("failed to load firmware: {}", e))?;
        if args.verbose {
            eprintln!("Pico 2 ELF loaded: {} bytes", data.len());
        }
        Ok(())
    }

    fn profile_counters(&self) -> ProfileCounters {
        self.soc().profile.clone()
    }
}

impl CliBoard for XiaoRp2350System {
    fn set_rp2350_boot_mode(&mut self, mode: Rp2350BootMode) -> Result<(), String> {
        self.soc_mut().set_boot_mode(mode)
    }
    fn as_rp2350(&self) -> Option<&mimop_rp2350::system::Rp2350System> {
        Some(self.soc())
    }
    fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        XiaoRp2350System::set_firmware_fingerprint(self, fingerprint);
    }
    fn flush_uart_on_halt(&mut self) {
        self.soc_mut().periph.uart0.write(0x30, 0);
        self.soc_mut().periph.uart1.write(0x30, 0);
    }
    fn leniencies(&self) -> Vec<&'static str> {
        describe_leniencies(
            self.soc()
                .leniencies()
                .into_iter()
                .map(|item| item.description()),
        )
    }

    fn print_trace_line(&self, regs: bool) {
        output::print_rp2350_trace_line(self.soc(), regs);
    }
    fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String> {
        if matches!(self.soc().boot_mode(), Rp2350BootMode::RomFlash(_)) {
            return load_rp2350_rom_flash(self.soc_mut(), data, args);
        }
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

impl CliBoard for XiaoCh32x035System {
    fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        self.set_firmware_fingerprint(fingerprint)
    }

    fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String> {
        let loaded = self.load_elf(data)?;
        if args.verbose {
            eprintln!("CH32X035 ELF loaded at {:#x}", loaded.entry_point);
        }
        Ok(())
    }

    fn print_trace_line(&self, _regs: bool) {
        eprintln!("{}", self.debug_summary())
    }

    fn gdb_session(&mut self, _endpoint: debug::Endpoint<'_>) -> Result<(), String> {
        Err("GDB debugging is unavailable for CH32X035".into())
    }

    fn bmp_session(
        &mut self,
        _endpoint: debug::Endpoint<'_>,
        _keep_alive: bool,
        _until: Limit,
    ) -> Result<(), String> {
        Err("probe-rs debugging is unavailable for CH32X035".into())
    }
}

impl CliBoard for ArduinoUnoSystem {
    fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        ArduinoUnoSystem::set_firmware_fingerprint(self, fingerprint);
    }
    fn print_trace_line(&self, regs: bool) {
        output::print_avr_trace_line(self.soc(), regs);
    }

    fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String> {
        let fuses = &mut self.soc_mut().flash_controller.fuses;
        if let Some(value) = args.lfuse {
            fuses.low = value;
        }
        if let Some(value) = args.hfuse {
            fuses.high = value;
        }
        if let Some(value) = args.efuse {
            fuses.extended = value;
        }
        if let Some(value) = args.lock_bits {
            fuses.lock = value;
        }
        let firmware_path = args
            .firmware
            .as_ref()
            .ok_or("firmware file is required")?
            .to_string_lossy();
        if firmware_path.ends_with(".bin") || args.load_addr.is_some() {
            let addr = args.load_addr.unwrap_or(0) as usize;
            self.soc_mut().load_flash(addr, data);
            self.soc_mut().cpu.pc = self.soc().flash_controller.reset_pc();
            if args.verbose {
                eprintln!("Raw binary loaded: addr=0x{:04X} size={}", addr, data.len());
            }
        } else if firmware_path.ends_with(".hex") || is_ihex(data) {
            let bytes = load_ihex(self.soc_mut(), data)?;
            if args.verbose {
                eprintln!("Intel HEX loaded: {} bytes into flash", bytes);
            }
        } else {
            BoardSystemTrait::load_elf(self, data)
                .map_err(|e| format!("failed to load firmware: {}", e))?;
            if args.verbose {
                eprintln!("AVR ELF loaded: {} bytes", data.len());
            }
        }
        Ok(())
    }
}

macro_rules! stm32_bmp_session {
    ($fresh:expr, $bmp:path) => {
        fn bmp_session(
            &mut self,
            endpoint: debug::Endpoint<'_>,
            keep_alive: bool,
            until: Limit,
        ) -> Result<(), String> {
            let loaded = std::mem::replace(self.soc_mut(), ($fresh)());
            let mut clock = mimop_record::time::Timeline::new(0, u64::from(loaded.sys_clk_hz()));
            let limit = until.due(&clock);
            let deadline = match until {
                Limit::Tick(_) => None,
                Limit::Duration(_) => Some(Box::new(move |tick, hz| {
                    clock.note(tick, hz);
                    until.due(&clock)
                }) as Box<dyn FnMut(u64, u64) -> u64>),
            };
            *self.soc_mut() =
                debug::listen_bmp($bmp(loaded, limit, deadline), endpoint, keep_alive)?
                    .into_system();
            Ok(())
        }
    };
}

macro_rules! stm32_cli_board {
    ($board:ty, $name:literal, $fresh:expr, $bmp:path) => {
        impl CliBoard for $board {
            fn last_watchdog_reset(&self) -> Option<(&'static str, Tick)> {
                self.soc().last_watchdog_reset()
            }
            fn gdb_session(&mut self, endpoint: debug::Endpoint<'_>) -> Result<(), String> {
                run_gdb_server(self.soc_mut(), $fresh, endpoint)
            }
            stm32_bmp_session!($fresh, $bmp);

            fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
                <$board>::set_firmware_fingerprint(self, fingerprint);
            }
            fn print_trace_line(&self, regs: bool) {
                let cpu = self.soc().cpu();
                output::print_stm32_trace_line(
                    self.current_tick().0,
                    cpu.pc(),
                    &cpu.r,
                    cpu.sp_main(),
                    cpu.lr(),
                    regs,
                );
            }

            fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String> {
                if !is_elf(data) {
                    return Err(format!("{} currently accepts ELF firmware only", $name));
                }
                BoardSystemTrait::load_elf(self, data)?;
                if args.verbose {
                    eprintln!("{} ELF loaded: {} bytes", $name, data.len());
                }
                Ok(())
            }
        }
    };
}
stm32_cli_board!(
    NucleoF411reSystem,
    "Nucleo-F411RE",
    || { mimop_stm32f4::system::Stm32f411System::new(None) },
    mimop_stm32f4::system::bmp::Target::with_limit
);
stm32_cli_board!(
    NucleoF446reSystem,
    "Nucleo-F446RE",
    || { mimop_stm32f4::f446::Stm32f446System::new(None) },
    mimop_stm32f4::system::bmp::Target::with_limit
);
stm32_cli_board!(
    NucleoH743zi2System,
    "Nucleo-H743ZI2",
    || { mimop_stm32h743::system::Stm32h743System::new(None) },
    mimop_stm32h743::system::bmp::Target::with_limit
);
stm32_cli_board!(
    NucleoH753ziSystem,
    "Nucleo-H753ZI",
    || { mimop_stm32h743::system::Stm32h743System::with_part(mimop_stm32h743::Part::H753, None) },
    mimop_stm32h743::system::bmp::Target::with_limit
);
stm32_cli_board!(
    BluePillSystem,
    "Blue Pill",
    || { mimop_stm32f103::system::Stm32f103System::new(None) },
    mimop_stm32f103::system::bmp::Target::with_limit
);
stm32_cli_board!(
    NucleoL476rgSystem,
    "Nucleo-L476RG",
    || { mimop_stm32l476::system::Stm32l476System::new(true) },
    mimop_stm32l476::system::bmp::Target::with_limit
);

impl CliBoard for NucleoG071rbSystem {
    stm32_bmp_session!(
        || mimop_stm32g071::system::Stm32g071System::new(None),
        mimop_stm32g071::system::bmp::Target::with_limit
    );

    fn last_watchdog_reset(&self) -> Option<(&'static str, Tick)> {
        self.soc().last_watchdog_reset()
    }
    fn gdb_session(&mut self, endpoint: debug::Endpoint<'_>) -> Result<(), String> {
        run_gdb_server(
            self.soc_mut(),
            || mimop_stm32g071::system::Stm32g071System::new(None),
            endpoint,
        )
    }
    fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        NucleoG071rbSystem::set_firmware_fingerprint(self, fingerprint);
    }
    fn print_trace_line(&self, regs: bool) {
        output::print_g071_trace_line(self.soc(), regs);
    }

    fn load_firmware(&mut self, data: &[u8], args: &RunArgs) -> Result<(), String> {
        if !is_elf(data) {
            return Err("Nucleo-G071RB currently accepts ELF firmware only".into());
        }
        BoardSystemTrait::load_elf(self, data)?;
        if args.verbose {
            eprintln!("Nucleo-G071RB ELF loaded: {} bytes", data.len());
        }
        Ok(())
    }
}

pub(crate) fn create_board(
    board: Board,
    st_link_mco: Option<StLinkMco>,
    variant: &VariantArgs,
) -> Result<Box<dyn CliBoard>, String> {
    let mco = board.mco_enabled(st_link_mco)?;
    let config = errata_cmd::resolve(board, variant)?;
    if let Some((ref config, _)) = config {
        Ok(match board {
            Board::Pico => {
                Box::new(PicoSystem::with_errata(config.clone()).map_err(|e| e.to_string())?)
            }
            Board::Pico2 => {
                Box::new(Pico2System::with_errata(config.clone()).map_err(|e| e.to_string())?)
            }
            Board::XiaoRp2040 => {
                Box::new(XiaoRp2040System::with_errata(config.clone()).map_err(|e| e.to_string())?)
            }
            Board::XiaoRp2350 => {
                Box::new(XiaoRp2350System::with_errata(config.clone()).map_err(|e| e.to_string())?)
            }
            Board::ArduinoUno
            | Board::NucleoF411re
            | Board::NucleoF446re
            | Board::NucleoH743zi2
            | Board::NucleoH753zi
            | Board::NucleoG071rb
            | Board::Nrf52840Dk
            | Board::XiaoNrf52840
            | Board::NucleoL476rg
            | Board::XiaoCh32x035
            | Board::BluePill => {
                unreachable!()
            }
        })
    } else {
        Ok(match board {
            Board::ArduinoUno => Box::new(ArduinoUnoSystem::new()),
            Board::NucleoF411re => Box::new(NucleoF411reSystem::with_st_link_mco(mco)),
            Board::NucleoF446re => Box::new(NucleoF446reSystem::with_st_link_mco(mco)),
            Board::NucleoH743zi2 => Box::new(NucleoH743zi2System::with_st_link_mco(mco)),
            Board::NucleoH753zi => Box::new(NucleoH753ziSystem::with_st_link_mco(mco)),
            Board::NucleoG071rb => Box::new(NucleoG071rbSystem::new()),
            Board::NucleoL476rg => Box::new(NucleoL476rgSystem::with_st_link_mco(mco)),
            Board::Nrf52840Dk => Box::new(mimop_nrf52840_dk::Dk::default()),
            Board::XiaoNrf52840 => Box::new(mimop_xiao_nrf52840::Xiao::default()),
            Board::XiaoCh32x035 => Box::new(XiaoCh32x035System::new()),
            Board::BluePill => Box::new(BluePillSystem::new()),
            _ => unreachable!(),
        })
    }
}

fn resolve_boot_mode(args: &RunArgs, board: Board) -> Result<BootMode, String> {
    if args.boot.unwrap_or_default() == BootArg::Direct {
        if args.bootrom.is_some() {
            return Err("--bootrom requires --boot rom-flash".into());
        }
        return Ok(BootMode::DirectElf);
    }
    if !matches!(board, Board::Pico | Board::XiaoRp2040) {
        return Err("--boot rom-flash is not supported for this board".into());
    }
    let path = args
        .bootrom
        .clone()
        .or_else(|| std::env::var_os("MIMOP_RP2040_BOOTROM").map(PathBuf::from))
        .ok_or("--boot rom-flash requires --bootrom <file> or MIMOP_RP2040_BOOTROM")?;
    Ok(BootMode::RomFlash(load_boot_rom(&path, args.verbose)?))
}

fn load_rp2350_boot_rom(path: &std::path::Path, verbose: bool) -> Result<Rp2350BootRom, String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("failed to read boot ROM {}: {e}", path.display()))?;
    let rom = Rp2350BootRom::new(bytes).map_err(|e| match e {
        Rp2350BootRomError::WrongSize(size) => format!(
            "boot ROM {} has wrong size: {size} bytes (expected {RP2350_ROM_SIZE})",
            path.display()
        ),
        Rp2350BootRomError::InvalidHeader => format!(
            "boot ROM {} has invalid RP2350 reset vectors or signature",
            path.display()
        ),
    })?;
    report_boot_rom(
        "RP2350",
        rom.sha256_hex(),
        rom.identify().map(|known| known.name),
        verbose,
    );
    Ok(rom)
}

fn load_rp2350_rom_flash(
    sys: &mut mimop_rp2350::system::Rp2350System,
    data: &[u8],
    args: &RunArgs,
) -> Result<(), String> {
    let path = args.firmware.as_ref().ok_or("firmware file is required")?;
    if is_elf(data) || path.extension().is_some_and(|e| e == "elf") {
        sys.load_elf(data).map_err(|e| e.to_string())?;
    } else if is_uf2(data) || path.extension().is_some_and(|e| e == "uf2") {
        if !data.len().is_multiple_of(UF2_BLOCK_SIZE) {
            return Err(format!(
                "UF2 file size ({}) is not a multiple of 512",
                data.len()
            ));
        }
        for (i, block) in data.as_chunks::<UF2_BLOCK_SIZE>().0.iter().enumerate() {
            let word =
                |offset: usize| u32::from_le_bytes(block[offset..offset + 4].try_into().unwrap());
            if word(0) != UF2_MAGIC_START0
                || word(4) != UF2_MAGIC_START1
                || word(508) != UF2_MAGIC_END
            {
                return Err(format!("UF2 block {i} has invalid magic"));
            }
            let size = word(16) as usize;
            if size > 476 {
                return Err(format!("UF2 block {i} payload size {size} exceeds maximum"));
            }
            let flags = word(8);
            if flags & 1 != 0 {
                continue;
            }
            let family = (flags & 0x2000 != 0).then(|| word(28));
            if let Some(family) = family
                && !matches!(family, 0xe48b_ff57..=0xe48b_ff5b)
            {
                return Err(format!(
                    "UF2 block {i} has unsupported family 0x{family:08X}"
                ));
            }
            let address = word(12);
            let end = address as u64 + size as u64;
            if family == Some(0xe48b_ff57)
                && (address < 0x1000_0000 || end > 0x1000_0000u64 + sys.bus.xip().size() as u64)
            {
                continue;
            }
            load_rp2350_flash_bytes(sys, address, &block[32..32 + size])?;
        }
    } else {
        let address = args
            .load_addr
            .ok_or("raw binary requires --load-addr (e.g. --load-addr 0x10000000)")?;
        load_rp2350_flash_bytes(sys, address, data)?;
    }
    Ok(())
}

fn load_rp2350_flash_bytes(
    sys: &mut mimop_rp2350::system::Rp2350System,
    address: u32,
    data: &[u8],
) -> Result<(), String> {
    let end = address as u64 + data.len() as u64;
    if address < 0x1000_0000 || end > 0x1000_0000u64 + sys.bus.xip().size() as u64 {
        return Err(format!(
            "rom-flash requires a flash-range payload: 0x{address:08X} ({} bytes)",
            data.len()
        ));
    }
    sys.load_flash_bytes(address, data)
}

fn load_boot_rom(path: &std::path::Path, verbose: bool) -> Result<BootRom, String> {
    let bytes = std::fs::read(path)
        .map_err(|e| format!("failed to read boot ROM {}: {e}", path.display()))?;
    let rom = BootRom::new(bytes).map_err(|e| match e {
        BootRomError::WrongSize(size) => format!(
            "boot ROM {} has wrong size: {size} bytes (expected {ROM_SIZE})",
            path.display()
        ),
        BootRomError::InvalidHeader => format!(
            "boot ROM {} has invalid RP2040 reset vectors or signature",
            path.display()
        ),
    })?;
    report_boot_rom(
        "RP2040",
        rom.sha256_hex(),
        rom.identify().map(|known| known.name),
        verbose,
    );
    Ok(rom)
}

fn report_boot_rom(soc: &str, sha256: &str, identified: Option<&str>, verbose: bool) {
    if verbose {
        eprintln!("{soc} boot ROM SHA-256: {sha256}");
        if let Some(name) = identified {
            eprintln!("{soc} boot ROM: {name}");
        }
    }
    if identified.is_none() {
        eprintln!("warning: unknown {soc} boot ROM SHA-256 {sha256}");
    }
}

fn wave_schedule(args: &RunArgs, board: &dyn CliBoard) -> Result<InputSchedule, String> {
    let hz = board.sys_clk_hz();
    let mut sources = Vec::new();
    let mut source_names = vec!["startup".to_string()];
    let mut startup = Vec::new();
    if let Some(bits) = args.gpio_in {
        // The option sets the whole input word, so zero bits are driven low
        // (not released) on every pin the board can drive.
        let drivable = board.input_capabilities().gpio_drive_mask;
        for pin in 0..32u8 {
            let high = bits & (1u32 << pin) != 0;
            if drivable & (1u64 << pin) == 0 {
                if high {
                    return Err(format!(
                        "--gpio-in: GPIO {pin} cannot be driven on {}",
                        board.board_name()
                    ));
                }
                continue;
            }
            startup.push(InputEvent {
                at: At::Tick(0),
                action: Action::Gpio {
                    pin: PinRef::Number(pin),
                    level: if high { Level::High } else { Level::Low },
                },
            });
        }
    }
    startup.extend(args.ethernet.startup());
    sources.push(startup);
    for path in &args.input {
        source_names.push(path.display().to_string());
        let data = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let parsed = if path.extension().is_some_and(|x| x == "jsonl") {
            InputScript::from_jsonl(&data)
        } else if path.extension().is_some_and(|x| x == "json") {
            InputScript::from_json(&data)
        } else {
            InputScript::from_toml(&data)
        };
        sources.push(
            parsed
                .map_err(|e| format!("{}: {e}", path.display()))?
                .events,
        );
    }
    let map = stimulus::StimulusMap::parse(&args.stimulus_map)?;
    for path in &args.stimulus {
        source_names.push(path.display().to_string());
        let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let capture =
            VcdCapture::parse_bytes(&data).map_err(|e| format!("{}: {e}", path.display()))?;
        let converted =
            stimulus::convert(&capture, &map.entries, hz, &|name| board.pin_by_name(name))
                .map_err(|e| format!("{}: {e}", path.display()))?;
        for (name, target) in converted.summary {
            eprintln!("stimulus {}: {name} -> {target}", path.display());
        }
        for warning in converted.warnings {
            eprintln!("stimulus {}: {warning}", path.display());
        }
        sources.push(converted.events);
    }
    let schedule = InputSchedule::new(sources, hz, &|name| board.pin_by_name(name))
        .map_err(|e| e.to_string())?;
    schedule.validate(
        &board.input_capabilities(),
        &board.fault_capabilities(),
        &source_names,
        board.board_name(),
        args.gpio_in.is_some(),
    )?;
    Ok(schedule)
}

fn apply_startup_inputs(args: &RunArgs, board: &mut dyn CliBoard) -> Result<(), String> {
    let mut schedule = wave_schedule(args, board)?;
    for event in schedule.pop_due(0, None) {
        let outcome = apply(board, &event, 0).map_err(|e| e.to_string())?;
        if let Some(continuation) = outcome.continuation {
            schedule.push_continuation(continuation);
        }
    }
    if schedule.remaining() != 0 {
        return Err("debugger startup inputs must all be due at tick 0".into());
    }
    Ok(())
}

/// Load firmware and execute, returning the result.
/// Execute firmware under the requested board profile.
///
/// Returns `(board, result)` where `board` is kept alive so callers
/// (notably `cmd_check` and its assertion DSL) can evaluate
/// `AssertContext` queries against the live system after execution.
/// `cmd_run` discards the board.
#[cfg(feature = "scenario")]
pub type ScenarioResult = Option<mimop_scenario::report::ScenarioOutcome>;
#[cfg(not(feature = "scenario"))]
pub type ScenarioResult = Option<()>;

pub fn scenario_passed(scenario: &ScenarioResult) -> bool {
    #[cfg(feature = "scenario")]
    {
        scenario.as_ref().is_none_or(|outcome| outcome.passed)
    }
    #[cfg(not(feature = "scenario"))]
    {
        let _ = scenario;
        true
    }
}

pub(crate) fn validate_state_options(args: &RunArgs, check: bool) -> Result<(), String> {
    crate::live::validate(args, check, None)?;
    if observed_requested(args) {
        for (incompatible, present) in [
            ("--load-state", args.load_state.is_some()),
            ("--gdb", args.gdb.is_some()),
            ("--bmp", args.bmp.is_some()),
            ("--semihosting", args.semihosting),
        ] {
            if present {
                return Err(format!(
                    "coverage/profile output cannot be combined with {incompatible}"
                ));
            }
        }
        #[cfg(feature = "scenario")]
        if args.scenario.is_some() {
            return Err("coverage/profile output cannot be combined with --scenario".into());
        }
    }
    if args.load_state.is_some()
        && (args.load_addr.is_some() || args.entry_point.is_some() || args.initial_sp.is_some())
    {
        return Err(
            "--load-addr/--entry-point/--initial-sp cannot be combined with --load-state".into(),
        );
    }
    if args.load_state.is_some() && args.firmware.is_some() {
        return Err("firmware cannot be combined with --load-state".into());
    }
    if args.load_state.is_none() && args.firmware.is_none() {
        return Err("firmware is required unless --load-state is given".into());
    }
    if args.save_state_at.is_some() && args.save_state.is_none() {
        return Err("--save-state-at requires --save-state".into());
    }
    // The saved state carries its silicon and errata selection; a flag here
    // would be silently overridden by the restore.
    if args.load_state.is_some()
        && (args.variant.revision.is_some()
            || args.variant.package.is_some()
            || !args.variant.overrides.is_empty())
    {
        return Err(
            "--revision/--package/--errata cannot be combined with --load-state (the state file fixes the chip variant)"
                .into(),
        );
    }
    if args.load_state.is_none() && args.save_state.is_none() {
        return Ok(());
    }
    let mut incompatible = Vec::new();
    if !args.input.is_empty() {
        incompatible.push("--input");
    }
    if !args.stimulus.is_empty() {
        incompatible.push("--stimulus");
    }
    if args.record_input.is_some() {
        incompatible.push("--record-input");
    }
    #[cfg(feature = "scenario")]
    if args.scenario.is_some() {
        incompatible.push("--scenario");
    }
    if args.circuit.is_some() {
        incompatible.push("--circuit");
    }
    if args.gdb.is_some() {
        incompatible.push("--gdb");
    }
    if args.bmp.is_some() {
        incompatible.push("--bmp");
    }
    if args.rtt {
        incompatible.push("--rtt");
    }
    if args.vcd.is_some() {
        incompatible.push("--vcd");
    }
    if args.semihosting {
        incompatible.push("--semihosting");
    }
    if args.gpio_in.is_some() {
        incompatible.push("--gpio-in");
    }
    if !args.press_button.is_empty() {
        incompatible.push("--press-button");
    }
    if incompatible.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "--load-state/--save-state cannot be combined with {} (session inputs and output cursors are not saved)",
            incompatible.join(", ")
        ))
    }
}

fn observed_requested(args: &RunArgs) -> bool {
    args.coverage.is_some()
        || args.coverage_json.is_some()
        || args.profile_folded.is_some()
        || args.profile_json.is_some()
        || args.profile_top.is_some()
}

fn write_observed_outputs(
    args: &RunArgs,
    collector: &mut Collector,
    final_tick: u64,
) -> Result<(), String> {
    collector.finish(final_tick);
    if let Some(path) = &args.coverage {
        let trace = lcov::write(collector, args.coverage_strip_prefix.as_deref()).map_err(|e| {
            format!("--coverage: {e}; use --coverage-json for address-level coverage")
        })?;
        std::fs::write(path, trace).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    for (path, content) in [
        (args.coverage_json.as_ref(), json::coverage(collector)),
        (args.profile_folded.as_ref(), folded::write(collector)),
        (args.profile_json.as_ref(), json::profile(collector)),
    ] {
        if let Some(path) = path {
            std::fs::write(path, content).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    if let Some(limit) = args.profile_top {
        eprint!("{}", report::top(collector, limit as usize));
    }
    if args.verbose {
        let summary = collector.summary();
        let lines = summary
            .covered_lines
            .map(|(covered, total)| format!("{covered}/{total}"))
            .unwrap_or_else(|| "n/a".into());
        eprintln!(
            "coverage: {} retired, {} covered instructions, {lines} covered lines, {} profile ticks",
            summary.retired, summary.covered_instructions, summary.profile_ticks
        );
    }
    Ok(())
}

pub type Execution = (Box<dyn CliBoard>, RunResult, ScenarioResult);

fn report_components(board: &dyn CliBoard, verbose: bool) {
    if verbose && let Some((source, tick)) = board.last_watchdog_reset() {
        eprintln!("{source} reset at tick {}", tick.0);
    }
    for d in board.bus_devices() {
        if d.ever_routed {
            let suffix = if d.routed {
                ""
            } else {
                ", released by end of run"
            };
            eprintln!(
                "component {}: {} {}: routed{suffix}",
                d.index, d.instance, d.spec
            );
        } else {
            let reasons = d
                .signals
                .iter()
                .filter_map(|s| s.reason.as_deref())
                .collect::<Vec<_>>()
                .join("; ");
            eprintln!(
                "warning: --component {}: never routed ({}): {reasons}",
                d.spec, d.instance
            );
        }
        if verbose {
            for r in &d.signals {
                if let Some(reason) = &r.reason {
                    eprintln!("  {reason}");
                } else {
                    eprintln!("  {} {}: linked", r.signal, r.pin);
                }
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct WarningPrinter {
    restored_op_limits: usize,
}

impl WarningPrinter {
    pub(crate) fn print(&self, board: &dyn CliBoard) {
        for warning in board.lenient_mmio_warnings() {
            eprintln!("warning: {warning}");
        }
        for warning in board
            .op_limit_warnings()
            .into_iter()
            .skip(self.restored_op_limits)
        {
            eprintln!("warning: {warning}");
        }
    }

    pub(crate) fn on_error<T>(
        &self,
        board: &dyn CliBoard,
        result: Result<T, String>,
    ) -> Result<T, String> {
        if result.is_err() {
            self.print(board);
        }
        result
    }
}

/// A run without a result; its message is already on stderr.
pub struct RunFailure {
    pub exit_code: i32,
    /// UART0 output of an interrupted run.
    pub uart0_tx: Vec<u8>,
}

pub fn execute(
    args: &RunArgs,
    check: impl FnOnce(&dyn CliBoard, &[u8], &[u8]) -> bool,
) -> Result<Execution, RunFailure> {
    let mut failure = RunFailure {
        exit_code: 2,
        uart0_tx: Vec::new(),
    };
    execute_inner(args, &mut failure, check).map_err(|error| {
        eprintln!("error: {error}");
        failure
    })
}

fn execute_inner(
    args: &RunArgs,
    failure: &mut RunFailure,
    check: impl FnOnce(&dyn CliBoard, &[u8], &[u8]) -> bool,
) -> Result<Execution, String> {
    validate_state_options(args, false)?;
    let state_bytes = if let Some(path) = &args.load_state {
        Some(
            std::fs::read(path)
                .map_err(|e| format!("failed to read state {}: {e}", path.display()))?,
        )
    } else {
        None
    };
    let board = if let Some(bytes) = &state_bytes {
        let header = mimop_core::state::peek_state_header(bytes).map_err(|e| e.to_string())?;
        let from_file = Board::value_variants()
            .iter()
            .copied()
            .find(|board| board_id(*board) == header.id)
            .ok_or_else(|| format!("state file has unknown board '{}'", header.id))?;
        if let Some(explicit) = args.board
            && explicit != from_file
        {
            return Err(format!(
                "--board {} disagrees with state file board '{}'",
                board_id(explicit),
                header.id
            ));
        }
        from_file
    } else {
        args.board.unwrap_or(Board::Pico)
    };
    if board != Board::ArduinoUno
        && [args.lfuse, args.hfuse, args.efuse, args.lock_bits]
            .iter()
            .any(Option::is_some)
    {
        return Err("--lfuse, --hfuse, --efuse and --lock-bits require --board arduino-uno".into());
    }
    let resolved_variant = errata_cmd::resolve(board, &args.variant)?;
    #[cfg(feature = "scenario")]
    crate::scenario_cmd::validate(args)?;
    #[cfg(feature = "scenario")]
    let mut components = args.component.clone();
    #[cfg(feature = "scenario")]
    let scenario_source = crate::scenario_cmd::source(args, &mut components)?;
    #[cfg(not(feature = "scenario"))]
    let components = &args.component;
    let components = components.as_slice();
    if (args.gdb.is_some() || args.bmp.is_some())
        && (args.vcd.is_some()
            || !args.input.is_empty()
            || !args.stimulus.is_empty()
            || args.record_input.is_some())
    {
        return Err(
            "--gdb/--bmp cannot be combined with --vcd, --input, --stimulus, or --record-input"
                .into(),
        );
    }
    let boot_mode = if state_bytes.is_some()
        || (matches!(board, Board::Pico2 | Board::XiaoRp2350)
            && args.boot == Some(BootArg::RomFlash))
    {
        BootMode::DirectElf
    } else {
        resolve_boot_mode(args, board)?
    };
    let restore_variant = if let Some(state_bytes) = &state_bytes
        && matches!(
            board,
            Board::Pico | Board::XiaoRp2040 | Board::Pico2 | Board::XiaoRp2350
        ) {
        let header =
            mimop_core::state::peek_state_header(state_bytes).map_err(|e| e.to_string())?;
        let variant: mimop_rp_common::errata::ChipVariant =
            postcard::from_bytes(&header.variant)
                .map_err(|e| format!("invalid RP2040 variant in state header: {e}"))?;
        Some(VariantArgs {
            revision: Some(variant.stepping),
            package: Some(variant.package),
            overrides: Vec::new(),
        })
    } else {
        None
    };
    let mut sys = create_board(
        board,
        args.st_link_mco,
        restore_variant.as_ref().unwrap_or(&args.variant),
    )?;
    if args.verbose {
        sys.enable_led_events();
    }
    crate::live::validate(args, false, Some((sys.as_ref(), board_id(board))))?;
    args.ethernet.validate(sys.as_ref(), board_id(board))?;
    if let BootMode::RomFlash(_) = &boot_mode {
        sys.set_rp2040_boot_mode(boot_mode)?;
    }
    if state_bytes.is_none() && matches!(board, Board::Pico2 | Board::XiaoRp2350) {
        if args.boot == Some(BootArg::RomFlash) {
            let path = args
                .bootrom
                .clone()
                .or_else(|| std::env::var_os("MIMOP_RP2350_BOOTROM").map(PathBuf::from))
                .ok_or("--boot rom-flash requires --bootrom <file> or MIMOP_RP2350_BOOTROM")?;
            sys.set_rp2350_boot_mode(Rp2350BootMode::RomFlash(load_rp2350_boot_rom(
                &path,
                args.verbose,
            )?))?;
        } else if args.bootrom.is_some() {
            return Err("--bootrom requires --boot rom-flash".into());
        }
    }
    if let Some(policy) = args.mmio {
        BoardSystemTrait::set_mmio_policy(sys.as_mut(), policy.into())
            .map_err(|e| format!("--mmio: {e}"))?;
    }
    if let Some(policy) = args.op_limits {
        BoardSystemTrait::set_op_limit_policy(sys.as_mut(), policy.into())
            .map_err(|e| format!("--op-limits: {e}"))?;
    }
    let mut warnings = WarningPrinter::default();
    let data = if let Some(bytes) = &state_bytes {
        let mut env_rom_error = None;
        if let Some(path) = &args.bootrom {
            match board {
                Board::Pico | Board::XiaoRp2040 => sys
                    .set_rp2040_boot_mode(BootMode::RomFlash(load_boot_rom(path, args.verbose)?))?,
                Board::Pico2 | Board::XiaoRp2350 => sys.set_rp2350_boot_mode(
                    Rp2350BootMode::RomFlash(load_rp2350_boot_rom(path, args.verbose)?),
                )?,
                _ => return Err("--bootrom is supported only for RP2040 and RP2350 states".into()),
            }
        } else if matches!(board, Board::Pico | Board::XiaoRp2040)
            && let Some(path) = std::env::var_os("MIMOP_RP2040_BOOTROM").map(PathBuf::from)
        {
            let result = load_boot_rom(&path, args.verbose)
                .and_then(|rom| sys.set_rp2040_boot_mode(BootMode::RomFlash(rom)));
            if let Err(reason) = result {
                env_rom_error = Some(format!(
                    "MIMOP_RP2040_BOOTROM {} was not used: {reason}",
                    path.display()
                ));
            }
        } else if matches!(board, Board::Pico2 | Board::XiaoRp2350)
            && let Some(path) = std::env::var_os("MIMOP_RP2350_BOOTROM").map(PathBuf::from)
        {
            let result = load_rp2350_boot_rom(&path, args.verbose)
                .and_then(|rom| sys.set_rp2350_boot_mode(Rp2350BootMode::RomFlash(rom)));
            if let Err(reason) = result {
                env_rom_error = Some(format!(
                    "MIMOP_RP2350_BOOTROM {} was not used: {reason}",
                    path.display()
                ));
            }
        }
        sys.restore_board_state(bytes).map_err(|error| {
            if let Some(reason) = &env_rom_error {
                format!("{error} ({reason})")
            } else {
                error
            }
        })?;
        warnings.restored_op_limits = sys.op_limit_warnings().len();
        if args.bootrom.is_some()
            && sys
                .as_rp2040()
                .is_some_and(|soc| matches!(soc.boot_mode(), BootMode::DirectElf))
            || args.bootrom.is_some()
                && sys
                    .as_rp2350()
                    .is_some_and(|soc| matches!(soc.boot_mode(), Rp2350BootMode::DirectElf))
        {
            return Err("--bootrom was supplied for a DirectElf state".into());
        }
        Vec::new()
    } else {
        let path = args.firmware.as_ref().ok_or("firmware file is required")?;
        std::fs::read(path).map_err(|e| {
            format!(
                "failed to read {}: {e} (expected firmware or a project containing mimop.toml)",
                path.display()
            )
        })?
    };
    if (sys.as_rp2040().is_some() || sys.as_rp2350().is_some())
        && components.iter().any(
            |d| matches!(d,mimop_components::component::ComponentSpec::Bus(bus) if !bus.is_spi()),
        )
    {
        return Err(args.component_error(format!(
            "{} does not support --component for I2C",
            board_id(board)
        )));
    }
    if components
        .iter()
        .any(|d| matches!(d, mimop_components::component::ComponentSpec::Bus(_)))
        && !sys.bus_device_support()
    {
        return Err(
            args.component_error(format!("{} does not support --component", board_id(board)))
        );
    }
    let mut collector = if observed_requested(args) {
        if !is_elf(&data) {
            return Err("coverage/profile output requires ELF firmware; raw binary, UF2, and Intel HEX are unsupported".into());
        }
        let firmware =
            FirmwareInfo::parse(&data).map_err(|e| format!("coverage/profile ELF: {e}"))?;
        if args.coverage.is_some() && firmware.lines.is_none() {
            return Err(format!(
                "--coverage requires ELF DWARF line information ({}); use --coverage-json for address-level coverage",
                firmware.lines_error.as_deref().unwrap_or("none found")
            ));
        }
        Some(Collector::new(firmware))
    } else {
        None
    };
    // A restored board runs the variant stored in the file, not the board
    // default `resolved_variant` describes.
    if args.verbose
        && args.load_state.is_none()
        && let Some((config, set)) = &resolved_variant
    {
        errata_cmd::print_active(board, config, *set);
    }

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

    if !args.press_button.is_empty() && args.circuit.is_none() {
        return Err("--press-button requires --circuit".to_string());
    }

    let mut pressed_labels = Vec::new();
    for &btn_idx in &args.press_button {
        sys.press_button(btn_idx)
            .map_err(|e| format!("--press-button {}: {}", btn_idx, e))?;
        if let Some(label) = circuit_graph
            .as_ref()
            .and_then(|g| g.devices.get(btn_idx))
            .map(|d| d.label.clone())
        {
            if label.is_empty() {
                eprintln!(
                    "warning: --press-button {btn_idx} has an empty circuit label; replay may select another device"
                );
            } else if circuit_graph
                .as_ref()
                .is_some_and(|g| g.devices.iter().filter(|d| d.label == label).count() > 1)
            {
                eprintln!(
                    "warning: --press-button {btn_idx} has duplicate circuit label {label:?}; replay selects the first device"
                );
            }
            pressed_labels.push(label);
        }
        if args.verbose {
            eprintln!("Button {} pressed", btn_idx);
        }
    }

    if args.rtt && sys.rtt_capability().is_none() {
        return Err(format!("--rtt is not supported on {}", board_id(board)));
    }

    // Load firmware (board-specific format detection). Fully qualified:
    // `BoardSystem::load_firmware` (1-arg, host-independent) also exists.
    if args.load_state.is_none() {
        CliBoard::load_firmware(&mut *sys, &data, args)?;
        sys.set_firmware_fingerprint(Some(mimop_core::state::firmware_fingerprint(&data)));
    }

    mimop_components::component::attach_components(sys.as_mut(), components)
        .map_err(|e| args.component_error(format!("--component {e}")))?;
    // Fault policy after loading (a reload must not reset it; RP2350
    // boards keep it across `load_elf` anyway). Boards without fault
    // delivery reject an explicit choice rather than silently ignoring it.
    if let Some(policy) = args.fault_policy {
        BoardSystemTrait::set_fault_policy(sys.as_mut(), policy.into())
            .map_err(|e| format!("--fault-policy: {e}"))?;
    }
    if let Some(policy) = args.mmio
        && args.load_state.is_some()
    {
        let saved = sys.mmio_policy().ok_or("state board has no MMIO policy")?;
        if MmioPolicy::from(policy) != saved {
            let requested = match policy {
                MmioPolicyArg::Strict => "strict",
                MmioPolicyArg::Lenient => "lenient",
            };
            let in_file = match saved {
                MmioPolicy::Strict => "strict",
                MmioPolicy::Lenient => "lenient",
            };
            return Err(format!(
                "--mmio {requested} disagrees with state file MMIO policy '{in_file}'"
            ));
        }
    }
    if let Some(policy) = args.op_limits
        && args.load_state.is_some()
    {
        let saved = sys
            .op_limit_policy()
            .ok_or("state board has no operating-limit policy")?;
        let requested: OpLimitPolicy = policy.into();
        if requested != saved {
            return Err(format!(
                "--op-limits {requested} disagrees with state file operating-limit policy '{saved}'"
            ));
        }
    }

    if let Some(gdb_port) = args.gdb {
        if args.circuit.is_some() {
            return Err("--gdb and --circuit cannot be used together (GDB mode bypasses board-level circuit propagation)".to_string());
        }
        if args.rtt {
            return Err("--gdb and --rtt cannot be used together (RTT polling is not supported in GDB server mode)".to_string());
        }
        if args.bmp.is_some() {
            return Err("--gdb and --bmp cannot be used together".to_string());
        }
        apply_startup_inputs(args, sys.as_mut())?;
        let session = sys.gdb_session(debug::Endpoint::new(
            gdb_port,
            board,
            args.firmware.as_deref(),
            &data,
        ));
        warnings.print(sys.as_ref());
        session?;
        let result = sys.collect_result(Vec::new(), Default::default());
        return Ok((sys, result, None));
    }

    if let Some(bmp_port) = args.bmp {
        if args.gdb.is_some() {
            return Err("--bmp and --gdb cannot be used together".to_string());
        }
        if args.circuit.is_some() {
            return Err("--bmp and --circuit cannot be used together".to_string());
        }
        if args.rtt {
            return Err("--bmp and --rtt cannot be used together (RTT polling is not supported in BMP server mode)".to_string());
        }
        apply_startup_inputs(args, sys.as_mut())?;
        let session = sys.bmp_session(
            debug::Endpoint::new(bmp_port, board, args.firmware.as_deref(), &data),
            args.bmp_keep_alive,
            args.timeout.unwrap_or(Limit::Tick(u64::MAX)),
        );
        warnings.print(sys.as_ref());
        session?;
        let result = sys.collect_result(Vec::new(), Default::default());
        return Ok((sys, result, None));
    }

    let trace = args.trace || args.trace_regs;
    let interactive = args
        .uart
        .iter()
        .chain(&args.usb)
        .any(crate::serial_link::Spec::interactive);
    let start = sys.current_tick().0;
    let timeout = match args.timeout {
        Some(limit) => limit,
        None if interactive || args.web.is_some() || args.steps.is_some() => Limit::Tick(u64::MAX),
        None => Limit::Tick(
            start
                .checked_add(100_000)
                .ok_or("restored tick plus default 100000-tick budget overflows u64")?,
        ),
    };
    for (flag, limit) in [
        ("--timeout", Some(timeout)),
        ("--save-state-at", args.save_state_at),
    ] {
        if let Some(Limit::Tick(t)) = limit
            && t < start
        {
            return Err(format!(
                "{flag} {t}tick is earlier than restored tick {start}"
            ));
        }
    }

    // RTT reader uses the board's advertised SRAM window.
    let mut rtt_reader = if args.rtt {
        if args.verbose {
            let sym_addr = RttReader::find_rtt_symbol(&data);
            if let Some(addr) = sym_addr {
                eprintln!("RTT: _SEGGER_RTT symbol at {:#010x}", addr);
            } else {
                eprintln!("RTT: no ELF symbol, will scan SRAM each poll");
            }
        }
        // Take the SRAM window from the board's own RTT capability instead
        // of restating the RP2040 literals here, so the range cannot drift
        // away from the board that will be polled. `scan_range` is `Copy`,
        // so the `&mut sys` borrow ends on this statement.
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

    let schedule = wave_schedule(args, sys.as_ref());
    let schedule = warnings.on_error(sys.as_ref(), schedule)?;
    let mut session = Session::new(SessionOptions {
        step_mode: args.steps.is_some() || trace || args.vcd.is_some() || collector.is_some(),
    });
    if args.load_state.is_some() {
        session.resume_usb(sys.as_mut());
    }
    let mut web_interrupt = None;
    if args.web.is_some()
        || interactive
        || args.ethernet.pcap.is_some()
        || args.vcd.is_some()
        || args.record_input.is_some()
    {
        let flag = crate::interrupt::install()?;
        if args.web.is_some() {
            web_interrupt = Some(flag.clone())
        }
        session.set_interrupt(flag);
    }
    let mut limit = u64::MAX;
    let origin = (args.web.is_some()
        || args.verbose
        || args.save_state_at.is_some()
        || schedule.remaining() > 0)
        .then(|| session.track_time(sys.as_ref()));
    for bound in [Some(timeout), args.save_state_at].into_iter().flatten() {
        match bound {
            Limit::Tick(t) => limit = limit.min(t),
            Limit::Duration(t) => session.set_duration(sys.as_ref(), t),
        }
    }
    args.ethernet.start(&mut session, sys.as_mut(), &schedule)?;
    session.set_schedule(schedule);
    for label in pressed_labels {
        session.record_preapplied(
            Action::Button {
                name: label,
                pressed: true,
            },
            0,
        );
    }
    #[cfg(feature = "scenario")]
    if let Some(compiled) = scenario_source {
        let outcome = crate::scenario_cmd::drive(args, sys.as_mut(), session, compiled);
        report_components(sys.as_ref(), args.verbose);
        warnings.print(sys.as_ref());
        let (mut report, outcome) = outcome?;
        for warning in &report.warnings {
            eprintln!("input: {warning}");
        }
        // The outcome repeats the input warnings.
        for warning in &outcome.warnings {
            if !report.warnings.contains(warning) {
                eprintln!("scenario: {warning}");
            }
        }
        crate::ethernet_cmd::report(args.verbose, report.capture);
        print_applied_faults(args, &report.applied);
        write_recorded_input(args, &report.applied)?;
        if outcome.failure.as_ref().is_some_and(|f| {
            f.kind == mimop_scenario::report::FailureKind::RunLimit && f.message == "interrupted"
        }) {
            *failure = RunFailure {
                exit_code: crate::interrupt::EXIT_CODE,
                uart0_tx: std::mem::take(&mut report.uart_tx[0]),
            };
            return Err(format!("interrupted at tick {}", sys.current_tick().0));
        }
        let circuit_devices = collect_circuit_devices(sys.as_ref(), circuit_graph.as_ref());
        let result = sys.collect_result(circuit_devices, report.uart_tx);
        return Ok((sys, result, Some(outcome)));
    }
    if let Some(path) = &args.vcd {
        let setup = (|| {
            let gpio_count = sys.gpio_output_state().pin_count;
            let port_mask = sys.input_capabilities().paced_uart_ports;
            let ports = (8 - port_mask.leading_zeros()) as u8;
            let selected = signal::select(args.vcd_signals.as_deref(), gpio_count, ports)?;
            let file =
                std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
            session.start_recording(sys.as_mut(), std::io::BufWriter::new(file), selected)
        })();
        warnings.on_error(sys.as_ref(), setup)?;
    }
    let mut live = crate::live::Live::new(args, sys.as_mut(), &mut session, board_id(board))?;
    if let Some(steps) = args.steps {
        let mut last_rtt_tick = sys.current_tick().0;
        for step_count in 0..steps {
            if sys.current_tick().0 >= limit.min(session.deadline()) {
                break;
            }
            if !live.service(&mut session, sys.as_mut()) {
                break;
            }
            let stepped = if let Some(collector) = collector.as_mut() {
                session.step_observed(sys.as_mut(), collector)
            } else {
                session.step(sys.as_mut())
            };
            if !warnings.on_error(sys.as_ref(), stepped)? {
                break;
            }
            if trace {
                sys.print_trace_line(args.trace_regs);
            }
            if let Some(ref mut reader) = rtt_reader {
                let now = sys.current_tick().0;
                if now - last_rtt_tick >= RTT_POLL_TICKS || step_count + 1 == steps {
                    // `now` is read before acquiring the capability: the
                    // capability holds `sys` mutably for its whole scope,
                    // so any `&self` read must happen first.
                    if let Some(cap) = sys.rtt_capability() {
                        reader.poll_live(cap.memory, &mut live);
                    }
                    last_rtt_tick = now;
                }
            }
        }
    } else if trace || args.vcd.is_some() || collector.is_some() {
        let mut input_boundary = false;
        let mut last_rtt_tick = sys.current_tick().0;
        while sys.current_tick().0 < limit.min(session.deadline()) && !sys.is_halted() {
            if !live.service(&mut session, sys.as_mut()) {
                break;
            }
            // Leave the edge itself to Session so it records inputs and outputs in order.
            let input_due = session.next_stop().unwrap_or(limit);
            if !input_boundary
                && !trace
                && collector.is_none()
                && let Some(due) = sys.idle_deadline()
            {
                let stop = due
                    .min(limit)
                    .min(session.deadline())
                    .min(input_due)
                    .min(live.next_stop())
                    .min(if rtt_reader.is_some() {
                        last_rtt_tick.saturating_add(RTT_POLL_TICKS)
                    } else {
                        limit
                    });
                if stop.saturating_sub(1) > sys.current_tick().0 {
                    sys.run_until(Tick(stop - 1))
                }
            }
            let stepped = if let Some(collector) = collector.as_mut() {
                session.step_observed(sys.as_mut(), collector)
            } else {
                session.step(sys.as_mut())
            };
            if !warnings.on_error(sys.as_ref(), stepped)? {
                break;
            }
            if trace {
                sys.print_trace_line(args.trace_regs);
            }
            let now = sys.current_tick().0;
            input_boundary = input_due <= now;
            if let Some(ref mut reader) = rtt_reader
                && now - last_rtt_tick >= RTT_POLL_TICKS
            {
                if let Some(cap) = sys.rtt_capability() {
                    reader.poll_live(cap.memory, &mut live);
                }
                last_rtt_tick = now;
            }
        }
    } else {
        let mut last_rtt_tick = sys.current_tick().0;
        while sys.current_tick().0 < limit.min(session.deadline()) && !sys.is_halted() {
            if !live.service(&mut session, sys.as_mut()) {
                break;
            }
            let rtt_stop = if rtt_reader.is_some() {
                last_rtt_tick.saturating_add(RTT_POLL_TICKS)
            } else {
                limit
            };
            let advanced = if live.single_step {
                session.step(sys.as_mut()).map(|_| ())
            } else {
                session.run_until(sys.as_mut(), limit.min(rtt_stop).min(live.next_stop()))
            };
            warnings.on_error(sys.as_ref(), advanced)?;
            if let Some(ref mut reader) = rtt_reader
                && (args.web.is_none() || sys.current_tick().0 >= rtt_stop)
                && let Some(cap) = sys.rtt_capability()
            {
                reader.poll_live(cap.memory, &mut live);
                last_rtt_tick = sys.current_tick().0;
            }
        }
    }

    live.finish(&session, sys.as_ref(), args.verbose);
    let interrupted = session.interrupted();
    report_components(sys.as_ref(), args.verbose);
    warnings.print(sys.as_ref());

    // Final RTT poll to flush any remaining data
    if let Some(ref mut reader) = rtt_reader
        && let Some(cap) = sys.rtt_capability()
    {
        reader.poll_live(cap.memory, &mut live);
    }

    let circuit_devices = collect_circuit_devices(sys.as_ref(), circuit_graph.as_ref());

    if sys.is_halted() {
        sys.flush_uart_on_halt();
    }
    let elapsed = origin.map(|start| session.track_time(sys.as_ref()) - start);
    let step_limit = args.steps.is_some() && sys.current_tick().0 < limit.min(session.deadline());
    let mut report = session.finish(sys.as_mut())?;
    let mut web = live.web.take();
    let rtt = std::mem::take(&mut live.rtt);
    let uart_counts = live.flush(&report.uart_tx, &report.usb_tx);
    if let Some(collector) = collector.as_mut() {
        write_observed_outputs(args, collector, sys.current_tick().0)?;
    }
    for warning in &report.warnings {
        eprintln!("input: {warning}");
    }
    crate::ethernet_cmd::report(args.verbose, report.capture);
    print_applied_faults(args, &report.applied);
    write_recorded_input(args, &report.applied)?;
    let tick = sys.current_tick().0;
    if args.verbose
        && let Some(time) = elapsed
    {
        eprintln!("Elapsed: {}", position(time, tick));
    }
    if interactive && let Some(path) = &args.record_input {
        eprintln!(
            "recorded input: {} (repeat the run with it as --input and --timeout {tick}tick)",
            path.display()
        );
    }
    if report.remaining > 0 && !sys.is_halted() && !interrupted {
        let flag = if args.steps.is_some() {
            "--steps"
        } else {
            "--timeout"
        };
        eprintln!(
            "warning: {} input event(s) not reached: the run ended at {}; raise {flag}",
            report.remaining,
            position(elapsed.expect("scheduled input tracks time"), tick)
        );
    }
    let uart_counts = uart_counts?;
    if interrupted {
        clear_sent(args, &mut report.uart_tx);
        *failure = RunFailure {
            exit_code: crate::interrupt::EXIT_CODE,
            uart0_tx: std::mem::take(&mut report.uart_tx[0]),
        };
        return Err(format!("interrupted at tick {}", sys.current_tick().0));
    }
    if let Some(path) = &args.screenshot {
        let frame = sys
            .framebuffer()
            .ok_or("--screenshot requires an attached ST7789")?;
        std::fs::write(path, crate::png::png(&frame))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    if let Some(path) = &args.save_state {
        if let Some(at) = args.save_state_at
            && match at {
                Limit::Tick(t) => tick < t,
                Limit::Duration(t) => elapsed.unwrap() < t,
            }
        {
            return Err(format!(
                "--save-state-at {at} was not reached: execution stopped at {} ({}); no state was saved",
                position(elapsed.unwrap(), tick),
                if sys.is_halted() {
                    "halted"
                } else {
                    "--timeout or --steps limit"
                }
            ));
        }
        let bytes = sys.save_board_state()?;
        std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        if args.save_state_at.is_some() {
            eprintln!("state saved at {}", position(elapsed.unwrap(), tick));
        }
    }
    if args.verbose && !report.usb_tx.is_empty() {
        eprintln!("USB: {}", String::from_utf8_lossy(&report.usb_tx));
    }
    let failed = check(sys.as_ref(), &report.uart_tx[0], &report.usb_tx);
    if let (Some(web), Some(flag)) = (&mut web, web_interrupt) {
        let reason = if failed {
            "assertion failed"
        } else {
            sys.halt_reason().unwrap_or(if sys.is_halted() {
                "halted"
            } else if step_limit {
                "step limit"
            } else {
                "timeout"
            })
        };
        let reason = reason.to_owned();
        web.finish(
            sys.as_mut(),
            &report.usb_tx,
            &report.uart_tx,
            &rtt,
            &reason,
            &flag,
        );
    }
    clear_sent(args, &mut report.uart_tx);
    let mut result = sys.collect_result(circuit_devices, report.uart_tx);
    result.uart_counts = uart_counts;

    Ok((sys, result, None))
}

/// The output of a UART with a peer went there, not to stdout. A browser keeps it until now.
fn clear_sent(args: &RunArgs, tx: &mut [Vec<u8>; 8]) {
    for spec in args.uart.iter().filter(|s| s.interactive()) {
        tx[spec.port as usize].clear();
    }
}

fn print_applied_faults(args: &RunArgs, applied: &mimop_record::replay::AppliedLog) {
    if !(args.verbose || args.trace || args.trace_regs) {
        return;
    }
    let mut seen = std::collections::HashSet::new();
    for entry in &applied.entries {
        let Action::Fault(fault) = &entry.action else {
            continue;
        };
        if matches!(fault, mimop_core::fault::Fault::UartRx { .. }) && entry.delivered.is_empty() {
            continue;
        }
        if !seen.insert((entry.source, entry.index)) {
            continue;
        }
        let fault = applied
            .entries
            .iter()
            .find(|first| first.source == entry.source && first.index == entry.index)
            .and_then(|first| match &first.action {
                Action::Fault(fault) => Some(fault),
                _ => None,
            })
            .unwrap_or(fault);
        eprintln!("fault applied at tick {}: {fault}", entry.applied_tick);
    }
}

fn write_recorded_input(
    args: &RunArgs,
    applied: &mimop_record::replay::AppliedLog,
) -> Result<(), String> {
    if let Some(path) = &args.record_input {
        let script = applied.to_script();
        let data = if path.extension().is_some_and(|x| x == "jsonl") {
            script.to_jsonl()?
        } else if path.extension().is_some_and(|x| x == "json") {
            script.to_json()?
        } else {
            script.to_toml()?
        };
        std::fs::write(path, data).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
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
                mimop_components::gpio::runtime::DeviceState::Led { on } => {
                    DeviceStateSnapshot::Led { on: *on }
                }
                mimop_components::gpio::runtime::DeviceState::PushButton { pressed } => {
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
    sys: &mut mimop_atmega328p::system::Atmega328pSystem,
    data: &[u8],
) -> Result<usize, String> {
    let image = parse_ihex_with(data, |addr, bytes| {
        sys.load_flash(addr as usize, bytes);
        Ok(())
    })?;
    sys.cpu.pc = sys.flash_controller.reset_pc();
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

    if matches!(sys.boot_mode(), BootMode::DirectElf) {
        setup_cortex_m_reset(sys)?;
    }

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

    if matches!(sys.boot_mode(), BootMode::DirectElf) {
        sys.core0.cpu.pc = entry;
        sys.core0.cpu.sp_main = sp;
    }
    // VTOR is not set for raw binaries — use 0 (Cortex-M default).
    // The raw binary doesn't necessarily have a vector table at load_addr.
    if matches!(sys.boot_mode(), BootMode::DirectElf) {
        sys.set_boot_params(entry, sp, 0);
    }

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
    if matches!(sys.boot_mode(), BootMode::RomFlash(_)) {
        if addr < 0x1000_0000 || end > 0x1020_0000 {
            return Err(format!(
                "rom-flash requires a flash-range payload: 0x{addr:08X} ({} bytes)",
                data.len()
            ));
        }
        return sys.load_flash_bytes(addr, data);
    }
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

/// Reset from a UF2 or Intel HEX image. Since boot2 is not executed, a valid
/// boot2 CRC selects the standard application table at XIP base + 256;
/// otherwise validated tables at the XIP base, XIP + 256, ROM and SRAM are
/// tried in that order.
fn setup_cortex_m_reset(sys: &mut Rp2040System) -> Result<(), String> {
    // UF2 and HEX load into a freshly constructed system, so the bytes at the
    // XIP base, if any, came from this image. A valid table at the XIP base
    // wins over XIP + 256; the latter still serves application-only images
    // linked behind a boot2 slot they do not carry.
    let table = mimop_rp2040::boot2::select_vector_table(
        &sys.bus,
        true,
        &[0x1000_0000, 0x1000_0100, 0x0000_0000, 0x2000_0000],
    )?;
    sys.core0.cpu.sp_main = table.initial_sp;
    sys.core0.cpu.pc = table.entry_point;
    sys.core0.scs.nvic.write_reg(0xE000ED08, table.vtor);
    sys.set_boot_params(table.entry_point, table.initial_sp, table.vtor);
    Ok(())
}

/// Run subcommand: execute firmware and print UART output.
pub fn cmd_run(args: &RunArgs) -> i32 {
    if let Err(error) = validate_state_options(args, false) {
        eprintln!("error: {error}");
        return 2;
    }
    if args.semihosting {
        return crate::semihost_cmd::cmd_run(args);
    }
    match execute(args, |_, _, _| false) {
        Ok((board, result, scenario)) => {
            if !args.uart.iter().any(|s| s.port == 0) {
                print!("{}", String::from_utf8_lossy(&result.uart0_tx));
            }

            if args.verbose {
                output::print_summary(&result);
                for item in board.leniencies() {
                    eprintln!("model leniency: {item}");
                }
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

            if !scenario_passed(&scenario) || result.halted {
                if let Some(reason) = &result.halt_reason {
                    eprintln!("HALTED: {}", reason);
                    if reason.contains("Breakpoint")
                        && (reason.contains("171")
                            || reason.contains("0xab")
                            || reason.contains("0xAB"))
                    {
                        eprintln!(
                            "hint: BKPT 0xAB is a semihosting call; rerun with --semihosting (or use mimop test-runner)"
                        );
                    }
                }
                output::print_lockup(&result);
                1
            } else {
                0
            }
        }
        Err(failure) => {
            if !args.uart.iter().any(|s| s.port == 0) {
                print!("{}", String::from_utf8_lossy(&failure.uart0_tx));
            }
            failure.exit_code
        }
    }
}

#[cfg(test)]
mod startup_input_tests {
    use super::*;
    use clap::Parser;

    #[derive(Parser)]
    struct TestArgs {
        #[command(flatten)]
        run: RunArgs,
    }

    #[test]
    fn debugger_plugs_ethernet_at_startup() {
        let args = TestArgs::parse_from(["test", "firmware.elf", "--ethernet"]).run;
        let mut board = create_board(Board::NucleoH743zi2, None, &args.variant).unwrap();
        apply_startup_inputs(&args, board.as_mut()).unwrap();
        assert!(board.ethernet().unwrap().cable_plugged());
    }

    #[test]
    fn gpio_in_drives_pico_pads_before_debugger_takes_soc() {
        let args = TestArgs::parse_from(["test", "firmware.bin", "--gpio-in", "0x5"]).run;
        let mut board = create_board(
            args.board.unwrap_or(Board::Pico),
            args.st_link_mco,
            &args.variant,
        )
        .unwrap();

        apply_startup_inputs(&args, board.as_mut()).unwrap();

        let driven = board.external_gpio_drive();
        assert_eq!(driven.drive & 0b111, 0b111);
        assert_eq!(driven.level & 0b111, 0b101);
        assert_eq!(board.gpio_pad_levels().unwrap() & 0b111, 0b101);
    }
}

#[cfg(test)]
mod reset_tests {
    use super::*;
    use clap::Parser;
    use mimop_rp2040::boot2::boot2_crc32;

    #[derive(Parser)]
    struct TestArgs {
        #[command(flatten)]
        run: RunArgs,
    }

    fn uf2_block(addr: u32, payload: &[u8]) -> [u8; 512] {
        let mut block = [0; 512];
        block[0..4].copy_from_slice(&UF2_MAGIC_START0.to_le_bytes());
        block[4..8].copy_from_slice(&UF2_MAGIC_START1.to_le_bytes());
        block[12..16].copy_from_slice(&addr.to_le_bytes());
        block[16..20].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        block[32..32 + payload.len()].copy_from_slice(payload);
        block[508..512].copy_from_slice(&UF2_MAGIC_END.to_le_bytes());
        block
    }

    fn rp2350_rom_flash_sys() -> mimop_rp2350::system::Rp2350System {
        let mut bytes = vec![0; RP2350_ROM_SIZE];
        bytes[..4].copy_from_slice(&0x2008_0000u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        bytes[0x10..0x14].copy_from_slice(b"Mu\x02\x04");
        bytes[0x100..0x102].copy_from_slice(&0xe7feu16.to_le_bytes());
        let mut sys = mimop_rp2350::system::Rp2350System::new();
        sys.set_boot_mode(Rp2350BootMode::RomFlash(Rp2350BootRom::new(bytes).unwrap()))
            .unwrap();
        sys
    }

    #[test]
    fn rp2350_uf2_skips_absolute_workaround_and_rejects_rp2040_family() {
        let args = TestArgs::parse_from(["test", "firmware.uf2"]).run;
        let mut data = Vec::new();
        for (i, family) in [0xe48b_ff59u32, 0xe48b_ff59, 0xe48b_ff57]
            .into_iter()
            .enumerate()
        {
            let address = if i == 2 {
                0x10ff_ff00
            } else {
                0x1000_0000 + i as u32 * 4
            };
            let mut block = uf2_block(address, &[1, 2, 3, 4]);
            block[8..12].copy_from_slice(&0x2000u32.to_le_bytes());
            block[28..32].copy_from_slice(&family.to_le_bytes());
            data.extend_from_slice(&block);
        }
        let mut non_main = uf2_block(0x2000_0000, &[9, 9, 9, 9]);
        non_main[8..12].copy_from_slice(&0x2001u32.to_le_bytes());
        non_main[28..32].copy_from_slice(&0xe48b_ff56u32.to_le_bytes());
        data.extend_from_slice(&non_main);
        let mut sys = rp2350_rom_flash_sys();
        load_rp2350_rom_flash(&mut sys, &data, &args).unwrap();
        assert_eq!(sys.bus.xip().read8(0x1000_0000), Some(1));
        assert_eq!(sys.bus.xip().read8(0x1000_0004), Some(1));
        data[28..32].copy_from_slice(&0xe48b_ff56u32.to_le_bytes());
        let err = load_rp2350_rom_flash(&mut rp2350_rom_flash_sys(), &data, &args).unwrap_err();
        assert!(err.contains("0xE48BFF56"), "{err}");
    }

    fn rom_flash_sys() -> Rp2040System {
        let mut rom = vec![0; ROM_SIZE];
        rom[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        rom[4..8].copy_from_slice(&0x101u32.to_le_bytes());
        rom[16..20].copy_from_slice(b"Mu\x01\x03");
        let mut sys = Rp2040System::new();
        sys.set_boot_mode(BootMode::RomFlash(BootRom::new(rom).unwrap()))
            .unwrap();
        sys
    }

    fn hex_record(address: u16, kind: u8, data: &[u8]) -> String {
        let mut bytes = vec![data.len() as u8];
        bytes.extend_from_slice(&address.to_be_bytes());
        bytes.push(kind);
        bytes.extend_from_slice(data);
        let checksum =
            0u8.wrapping_sub(bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
        let mut line = String::from(":");
        for byte in bytes.into_iter().chain([checksum]) {
            line.push_str(&format!("{byte:02X}"));
        }
        line.push('\n');
        line
    }

    #[test]
    fn rom_flash_non_elf_formats_load_parked_array() {
        let bytes = [0x32, 0x54, 0x76, 0x98];
        let args = TestArgs::try_parse_from([
            "test",
            "test.bin",
            "--boot",
            "rom-flash",
            "--load-addr",
            "0x10000000",
        ])
        .unwrap()
        .run;
        let mut sys = rom_flash_sys();
        load_raw_bin(&mut sys, &bytes, &args).unwrap();
        assert_eq!(&sys.bus.flash().as_slice()[..4], &bytes);
        assert_eq!(sys.bus.xip().size(), 0);

        let mut sys = rom_flash_sys();
        load_uf2(&mut sys, &uf2_block(0x1000_0000, &bytes), &args).unwrap();
        assert_eq!(&sys.bus.flash().as_slice()[..4], &bytes);
        assert_eq!(sys.bus.xip().size(), 0);

        let hex = format!(
            "{}{}{}",
            hex_record(0, 4, &[0x10, 0]),
            hex_record(0, 0, &bytes),
            hex_record(0, 1, &[])
        );
        let mut sys = rom_flash_sys();
        assert_eq!(
            load_ihex_rp2040(&mut sys, hex.as_bytes()).unwrap(),
            bytes.len()
        );
        assert_eq!(&sys.bus.flash().as_slice()[..4], &bytes);
        assert_eq!(sys.bus.xip().size(), 0);
    }

    #[test]
    fn rom_flash_rejects_sram_uf2() {
        let mut sys = rom_flash_sys();
        let args = TestArgs::try_parse_from(["test", "test.uf2", "--boot", "rom-flash"])
            .unwrap()
            .run;
        let error = load_uf2(&mut sys, &uf2_block(0x2000_0000, &[0x42]), &args).unwrap_err();
        assert!(
            error.contains("rom-flash requires a flash-range payload"),
            "{error}"
        );
    }

    #[test]
    fn uf2_boot2_uses_application_vector_table() {
        let mut boot2 = [0x55; 256];
        let crc = boot2_crc32(&boot2[..252]);
        boot2[252..].copy_from_slice(&crc.to_le_bytes());
        let mut table = [0; 8];
        table[..4].copy_from_slice(&0x2004_0000u32.to_le_bytes());
        table[4..].copy_from_slice(&0x1000_01c1u32.to_le_bytes());
        let mut uf2 = Vec::new();
        uf2.extend_from_slice(&uf2_block(0x1000_0000, &boot2));
        uf2.extend_from_slice(&uf2_block(0x1000_0100, &table));
        let args = TestArgs::try_parse_from(["test", "test.uf2"]).unwrap().run;
        let mut sys = Rp2040System::new();
        load_uf2(&mut sys, &uf2, &args).unwrap();
        assert_eq!(sys.core0.cpu.pc, 0x1000_01c0);
        assert_eq!(sys.core0.cpu.sp_main, 0x2004_0000);
        assert_eq!(sys.core0.scs.nvic.read_reg(0xe000_ed08), Some(0x1000_0100));
    }

    #[test]
    fn uf2_without_boot2_uses_xip_base_despite_nonzero_plus_256() {
        let mut image = [0x55; 264];
        image[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
        image[4..8].copy_from_slice(&0x1000_0021u32.to_le_bytes());
        image[256..260].copy_from_slice(&0x2004_0000u32.to_le_bytes());
        image[260..264].copy_from_slice(&0x1000_01c1u32.to_le_bytes());
        let args = TestArgs::try_parse_from(["test", "test.uf2"]).unwrap().run;
        let mut sys = Rp2040System::new();
        load_uf2(&mut sys, &uf2_block(0x1000_0000, &image), &args).unwrap();
        assert_eq!(sys.core0.cpu.pc, 0x1000_0020);
        assert_eq!(sys.core0.scs.nvic.read_reg(0xe000_ed08), Some(0x1000_0000));
    }

    #[test]
    fn uf2_application_only_at_plus_256_still_boots() {
        let mut table = [0; 8];
        table[..4].copy_from_slice(&0x2004_0000u32.to_le_bytes());
        table[4..].copy_from_slice(&0x1000_01c1u32.to_le_bytes());
        let args = TestArgs::try_parse_from(["test", "test.uf2"]).unwrap().run;
        let mut sys = Rp2040System::new();
        load_uf2(&mut sys, &uf2_block(0x1000_0100, &table), &args).unwrap();
        assert_eq!(sys.core0.cpu.pc, 0x1000_01c0);
        assert_eq!(sys.core0.scs.nvic.read_reg(0xe000_ed08), Some(0x1000_0100));
    }
}
