//! Board-level observation API for multi-architecture support.
//!
//! `Board` trait defines the common interface shared by CLI, WASM bridge,
//! and test harnesses. SoC internals are not exposed — only observable state.
//! See DESIGN.md §10.3.

use crate::assert_dsl::MemWidth;
use crate::exec_observe::ExecObserver;
pub use crate::lenient_mmio::MmioPolicy;
pub use crate::op_limits::{OpLimitPolicy, OpLimitWarning};
use crate::rtt_poller::RttCapability;
use crate::time::Tick;

/// Read registers, memory and execution counters without advancing time.
pub trait BoardDebug {
    fn profile(&self) -> Profile<'_> {
        Profile::Empty
    }
    /// CPU register snapshot as a trait object.
    ///
    /// Each architecture returns its own `Registers` implementation with
    /// native register widths preserved via `RegValue`. Only called for
    /// display/assertion (not a hot path). The RP2350 RISC-V core0 path
    /// returns [`UnimplementedRegisters`] until its register file is available.
    fn cpu_registers(&self) -> Box<dyn Registers>;

    /// Read `width` bytes from `addr` as an unsigned integer (little-endian).
    ///
    /// Used by the assertion DSL (`memory_u32[addr]` etc.) and
    /// fixture-driven tests. Returns `None` if the address is unmapped
    /// or the width exceeds the SoC's native word size.
    ///
    /// Implementations should read from the observable data memory
    /// (SRAM / XIP / peripheral regs where relevant); they are not
    /// required to support CPU instruction-fetch memory if that lives
    /// in a separate address space (e.g., AVR program memory — callers
    /// should use a separate API for flash reads).
    ///
    /// Not a hot path; called at most a handful of times per assertion.
    fn read_memory(&self, addr: u64, width: MemWidth) -> Option<u64>;
}
#[derive(Debug)]
pub enum Profile<'a> {
    Empty,
    Instructions(u64),
    Counters(&'a crate::profile::ProfileCounters),
}
pub use crate::board_io::{BoardInput, BoardSignals};

/// Load and run firmware on a board with observable signals and debug access.
pub trait Board: BoardSignals + BoardDebug {
    /// Stable identifier in saved state headers.
    fn state_id(&self) -> &'static str {
        self.board_name()
    }
    fn set_firmware_fingerprint(&mut self, _value: Option<[u8; 32]>) {}
    fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        None
    }

    /// Load ELF firmware.
    ///
    /// Parses the ELF, writes segments to memory, and sets the entry point.
    /// Architecture detection (EM_ARM / EM_AVR) is the implementor's responsibility.
    ///
    /// Note: callers that need a full state reset (tick, peripherals, halt flag)
    /// should reconstruct the board system before calling this method, as the
    /// current RP2040 implementations do not reset SoC state internally.
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String>;

    /// Execute one scheduler step. Returns `true` if progress was made.
    fn step_one(&mut self) -> bool;

    /// Single-step execution with architectural instruction and exception events.
    fn step_one_observed(&mut self, obs: &mut dyn ExecObserver) -> Result<bool, String> {
        let _ = obs;
        Err("execution observation is not supported on this board".into())
    }

    /// Run until the given tick limit. Stops early on halt.
    fn run_until(&mut self, limit: Tick);

    /// Whether `run_until_clock_change` stops at clock changes.
    fn stops_at_clock_changes(&self) -> bool {
        false
    }

    /// Like `run_until`, but if `stops_at_clock_changes` is true, stop at the first step
    /// boundary where `sys_clk_hz` differs from its value on entry.
    fn run_until_clock_change(&mut self, limit: Tick) {
        self.run_until(limit);
    }

    /// Whether the system has halted.
    fn is_halted(&self) -> bool;

    /// Halt reason, if halted.
    fn halt_reason(&self) -> Option<&str>;

    /// Current virtual tick.
    fn current_tick(&self) -> Tick;

    /// System clock frequency in Hz. RP2040: 125MHz, ATmega328P: 16MHz.
    fn sys_clk_hz(&self) -> u64;

    /// Debug summary string (register dump, etc.). Format is architecture-dependent.
    fn debug_summary(&self) -> String;

    /// Canonical board name used in the debug snapshot envelope
    /// Default `"unknown"`; each
    /// board overrides to return its selector string (`"pico"`,
    /// `"pico2"`, `"xiao-rp2040"`, `"xiao-rp2350"`, `"arduino-uno"`).
    fn board_name(&self) -> &'static str {
        "unknown"
    }

    /// Load firmware bytes, auto-detecting board-appropriate formats.
    ///
    /// Default: ELF only (delegates to [`Board::load_elf`]). Boards
    /// with additional canonical formats override this — e.g. Arduino UNO
    /// accepts Intel HEX (`:` first byte), and the RP2040 and RP2350 boards
    /// accept UF2. Host-specific formats that need extra parameters (raw
    /// binary + `--load-addr`) stay in the CLI.
    fn load_firmware(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        self.load_elf(data)
    }

    /// This board's RTT capability: the SRAM scan window **and** the
    /// memory accessor, advertised together.
    ///
    /// Default `None` — the board does not support RTT (Arduino UNO is
    /// the canonical example). Boards that do support it return both
    /// halves in one [`RttCapability`]:
    ///
    /// - RP2040 boards: [`RttScanRange::rp2040`](crate::rtt_poller::RttScanRange::rp2040)
    ///   (264 KB @ `0x2000_0000`) plus `&mut Rp2040System`, which
    ///   implements [`RttMemory`](crate::rtt_poller::RttMemory) via the
    ///   `DebugTarget` blanket impl.
    /// - RP2350 boards: [`RttScanRange::rp2350`](crate::rtt_poller::RttScanRange::rp2350)
    ///   (520 KB @ `0x2000_0000`, so control blocks in the upper SRAM half
    ///   are not silently dropped) plus `&mut Rp2350System`, which
    ///   implements `RttMemory` directly.
    /// - Nucleo-F411RE: [`RttScanRange::stm32f411re`](crate::rtt_poller::RttScanRange::stm32f411re)
    ///   (128 KB @ `0x2000_0000`) plus its direct SRAM accessor.
    ///
    /// **Why one method instead of two.** This used to be a pair —
    /// `rtt_memory()` and `rtt_scan_range()` — which let a board override
    /// one and forget the other. The web bridge then advertised RTT
    /// (`has_rtt() == true`) while `load_elf` silently skipped poller
    /// construction. With a single method the half-configured
    /// state is unrepresentable.
    ///
    /// Takes `&mut self` because
    /// [`RttMemory::write_memory`](crate::rtt_poller::RttMemory::write_memory)
    /// (`read_offset` writeback) needs it; hosts that only want a cheap `&self`
    /// capability check should cache the answer once at construction (see
    /// `WebSystem::has_rtt`). Callers that need only the geometry can
    /// destructure the `Copy` range and drop the borrow immediately:
    /// `board.rtt_capability().map(|cap| cap.scan_range)`.
    fn rtt_capability(&mut self) -> Option<RttCapability<'_>> {
        None
    }

    /// Select how architectural CPU faults are handled
    /// ([`FaultPolicy`]). Default: unsupported — boards whose SoC has no
    /// selectable fault delivery (AVR) return `Err` and keep their
    /// fixed behaviour. RP2040 and RP2350 boards forward it to the SoC.
    fn set_fault_policy(&mut self, _policy: FaultPolicy) -> Result<(), String> {
        Err("fault policy selection is not supported on this board".to_string())
    }

    /// The active [`FaultPolicy`], or `None` when the board has no
    /// selectable fault delivery.
    fn fault_policy(&self) -> Option<FaultPolicy> {
        None
    }

    /// Select how accesses to unmodelled MMIO peripherals are handled.
    ///
    /// Strict is accepted by default. Lenient requires either an SoC bus
    /// fallback or pre-existing plain-register semantics for the whole
    /// unmodelled peripheral space.
    fn set_mmio_policy(&mut self, policy: MmioPolicy) -> Result<(), String> {
        match policy {
            MmioPolicy::Strict => Ok(()),
            MmioPolicy::Lenient => {
                Err("this board does not provide lenient MMIO semantics".to_string())
            }
        }
    }

    /// The active [`MmioPolicy`], or `None` when the board has no selectable
    /// MMIO fault policy.
    fn mmio_policy(&self) -> Option<MmioPolicy> {
        None
    }

    /// Human-readable first-access records emitted by lenient MMIO mode.
    fn lenient_mmio_warnings(&self) -> Vec<String> {
        Vec::new()
    }

    /// Number of first-access records available for incremental polling.
    fn lenient_mmio_warning_count(&self) -> usize {
        0
    }

    /// First-access records from `start` onward.
    fn lenient_mmio_warnings_from(&self, _start: usize) -> Vec<String> {
        Vec::new()
    }

    /// Select how documented operating-condition limits are handled.
    /// Boards without such checks accept only the strict policy.
    fn set_op_limit_policy(&mut self, policy: OpLimitPolicy) -> Result<(), String> {
        match policy {
            OpLimitPolicy::Strict => Ok(()),
            OpLimitPolicy::Warn => Err("this board does not provide operating-limit checks".into()),
        }
    }

    fn op_limit_policy(&self) -> Option<OpLimitPolicy> {
        None
    }
    fn op_limit_warnings(&self) -> Vec<String> {
        Vec::new()
    }

    /// Structured report of a core lockup (a fault that could not be
    /// taken), when the board halted because of one. Default `None`.
    fn lockup_report(&self) -> Option<LockupReport> {
        None
    }
}

/// How a board with architectural fault delivery (RP2350 Cortex-M33)
/// handles a CPU fault (UsageFault / BusFault / MemManage / SVCall /
/// RCP NMI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum FaultPolicy {
    /// Deliver the exception architecturally (vector through VTOR,
    /// escalate to HardFault, lock up — halt — when nothing can be taken).
    #[default]
    Deliver,
    /// Halt *before* delivering, with the raw CPU error as the halt
    /// reason (diagnostics, CPU-level tests).
    HaltBeforeDelivery,
}

/// Structured lockup information (see [`Board::lockup_report`]).
/// Architecture-neutral strings plus the Cortex-M fault status registers
/// of the locked-up core.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LockupReport {
    /// Core that locked up.
    pub core: u32,
    /// Human-readable cause (e.g. `UsageFault(UNDEFINSTR)`).
    pub cause: String,
    /// Active exception number when the lockup happened (0 = Thread).
    pub active_exception: u16,
    /// Name of the active exception (`Thread mode`, `HardFault`, `NMI` ...).
    pub active_name: String,
    /// PC of the faulting context.
    pub pc: u32,
    /// CFSR / HFSR of the locked-up core.
    pub cfsr: u32,
    pub hfsr: u32,
    /// BFAR when CFSR.BFARVALID is set.
    pub bfar: Option<u32>,
    /// MMFAR when CFSR.MMARVALID is set.
    pub mmfar: Option<u32>,
}

impl std::fmt::Display for LockupReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "core{} lockup in {} (exception {}): {} at pc={:#010x} CFSR={:#010x} HFSR={:#010x}",
            self.core,
            self.active_name,
            self.active_exception,
            self.cause,
            self.pc,
            self.cfsr,
            self.hfsr
        )?;
        if let Some(bfar) = self.bfar {
            write!(f, " BFAR={bfar:#010x}")?;
        }
        if let Some(mmfar) = self.mmfar {
            write!(f, " MMFAR={mmfar:#010x}")?;
        }
        Ok(())
    }
}

/// Static board metadata: name, flash size, pin mapping.
///
/// This trait defines only static, declarative data about a board's fixed
/// wiring. Runtime behavior (LED observation, USB attach, BOOTSEL) belongs to
/// each board crate's own System type, NOT here.
///
/// Design rationale: DESIGN.md §7.1 specifies board profiles as static layers
/// baked into WASM at build time. Behavior hooks were removed because:
/// - LED implementations vary (GPIO direct, CYW43 WL_GPIO, multiple LEDs, none)
/// - USB attach varies (GPIO24 on Pico, CYW43 WL_GPIO2 on Pico W)
/// - These require board-owned state that doesn't fit a shared SoC-level trait
///
/// Lives in `mimop` (not `mimop-rp2040`) because board profiles
/// are SoC-agnostic — RP2350 boards need the same vocabulary without pulling in
/// the RP2040 SoC crate. `mimop_rp2040::board` re-exports it unchanged.
pub trait BoardMeta {
    const NAME: &'static str;
    /// Informational only — actual XIP size is hardcoded in SoC bus (2MB).
    /// Will be plumbed to SoC constructor when custom boards need different sizes.
    const FLASH_SIZE: usize;
    const PIN_MAP: &'static [PinMapping];
}

/// Physical pin function on a board header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PinFunction {
    /// General-purpose GPIO pin.
    Gpio(u8),
    /// GPIO pin with ADC capability. (gpio_number, adc_channel)
    GpioAdc(u8, u8),
    /// 3.3V power output.
    Power3v3,
    /// 3.3V regulator enable (input, active high).
    Power3v3En,
    /// VSYS power input (1.8V–5.5V).
    PowerVsys,
    /// USB VBUS (5V).
    Vbus,
    /// Ground.
    Gnd,
    /// RUN pin (active-low reset).
    Run,
    /// ADC voltage reference.
    AdcVref,
}

/// Mapping from physical header pin number to its function.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct PinMapping {
    pub physical_pin: u8,
    pub function: PinFunction,
}

/// Firmware load result. Architecture-independent.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LoadResult {
    /// Number of segments loaded.
    pub segments_loaded: usize,
    /// Total bytes loaded.
    pub bytes_loaded: usize,
    /// Entry point address. ARM: reset vector, AVR: 0x0000.
    pub entry_point: u32,
}

/// GPIO output state snapshot. MCU pin number-based bitmask.
///
/// Board pin numbers (D0-D13, etc.) are mapped by the board crate.
///
/// Generic over the bitmask type `T`. SoCs with <=32 pins (RP2040, ATmega328P)
/// use `GpioSnapshot<u32>` internally and convert to `GpioSnapshot<u64>` at the
/// `Board` trait boundary. SoCs with >32 pins (RP2350: 48 GPIO) use
/// `GpioSnapshot<u64>` directly.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GpioSnapshot<T = u64> {
    /// Output value bitmask (bit N = GPIO N output level).
    pub output: T,
    /// Output enable bitmask (bit N = GPIO N is output mode).
    pub output_enable: T,
    /// Number of GPIO pins on this SoC. RP2040: 30, RP2350: 48, ATmega328P: 23.
    pub pin_count: u8,
}

impl From<GpioSnapshot<u32>> for GpioSnapshot<u64> {
    fn from(s: GpioSnapshot<u32>) -> Self {
        Self {
            output: u64::from(s.output),
            output_enable: u64::from(s.output_enable),
            pin_count: s.pin_count,
        }
    }
}

/// Outcome of [`BoardInput::push_uart_rx_paced`].
///
/// Hosts use this to surface *why* a byte never reached the firmware —
/// pasting into a cold-booted board (before `uart_init` runs) is otherwise
/// an invisible failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum UartRxAccept {
    /// Byte queued on the wire. `due_tick` is the virtual tick at which it
    /// enters the RX FIFO, or `None` for boards using the immediate path.
    Accepted { due_tick: Option<u64> },
    /// The receiver is disabled (PL011 UARTEN/RXE clear, AVR RXEN0 clear).
    ReceiverDisabled,
    /// The baud generator has not been programmed yet (PL011 IBRD=FBRD=0).
    BaudUnconfigured,
    /// The in-flight queue is full; `retry_tick` is when a slot frees up.
    QueueFull { retry_tick: u64 },
    /// No such UART port on this board.
    UnknownPort,
    /// This receiver does not model the requested line error.
    UnsupportedError,
}

impl UartRxAccept {
    /// Whether the byte was taken by the emulator.
    pub fn is_accepted(self) -> bool {
        matches!(self, UartRxAccept::Accepted { .. })
    }

    /// Short, host-facing reason for a rejection (`None` when accepted).
    ///
    /// This is the single definition of these strings: hosts forward them
    /// verbatim rather than composing their own, so the wording cannot
    /// drift between call sites. Today the only host that does is the web
    /// worker's warning banner (via `UartRxPushSummary`).
    ///
    /// The two "firmware has not initialised the UART yet" cases carry an
    /// explicit next step. Dropping a pre-`uart_init` paste is a deliberate
    /// design choice — holding the bytes would make their arrival tick
    /// depend on host timing, which is exactly the coupling WF-E removes —
    /// but from the user's seat it looks like typing into a dead terminal,
    /// so the message has to say what to do about it. See DESIGN.md §10.3
    /// "既知の制限: 初期化前の入力は破棄される".
    pub fn reject_reason(self) -> Option<&'static str> {
        match self {
            UartRxAccept::Accepted { .. } => None,
            UartRxAccept::ReceiverDisabled => Some(
                "UART receiver disabled (firmware has not enabled UARTEN/RXE) \
                 — wait until the firmware has initialized the UART, then send again",
            ),
            UartRxAccept::BaudUnconfigured => Some(
                "UART baud rate not configured yet (firmware has not programmed the divisors) \
                 — wait until the firmware has initialized the UART, then send again",
            ),
            UartRxAccept::QueueFull { .. } => Some("UART RX wire queue full"),
            UartRxAccept::UnknownPort => Some("no such UART port on this board"),
            UartRxAccept::UnsupportedError => Some("UART line error is unsupported on this board"),
        }
    }
}

/// Register value with preserved width.
///
/// Each variant carries the native width of the register:
/// AVR GPRs are `U8`, AVR SP is `U16`, ARM/RISC-V GPRs are `U32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RegValue {
    U8(u8),
    U16(u16),
    U32(u32),
}

impl RegValue {
    /// Widen to u64 for uniform comparison.
    pub fn as_u64(self) -> u64 {
        match self {
            RegValue::U8(v) => u64::from(v),
            RegValue::U16(v) => u64::from(v),
            RegValue::U32(v) => u64::from(v),
        }
    }

    /// Bit width of the register.
    pub fn bit_width(self) -> u8 {
        match self {
            RegValue::U8(_) => 8,
            RegValue::U16(_) => 16,
            RegValue::U32(_) => 32,
        }
    }

    /// Maximum value representable by this width.
    pub fn max_value(self) -> u64 {
        match self {
            RegValue::U8(_) => u64::from(u8::MAX),
            RegValue::U16(_) => u64::from(u16::MAX),
            RegValue::U32(_) => u64::from(u32::MAX),
        }
    }
}

impl std::fmt::Display for RegValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RegValue::U8(v) => write!(f, "0x{v:02X}"),
            RegValue::U16(v) => write!(f, "0x{v:04X}"),
            RegValue::U32(v) => write!(f, "0x{v:08X}"),
        }
    }
}

/// Named register entry for iteration.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct RegEntry {
    pub name: &'static str,
    pub value: RegValue,
}

/// Architecture-independent CPU register access.
///
/// Each SoC crate implements this for its own register type (e.g.,
/// `ArmRegisters`, `AvrRegisters`). The trait provides uniform access
/// for display and `--assert` DSL lookups without a central enum.
pub trait Registers: std::fmt::Debug {
    /// Look up a register by name (case-insensitive).
    ///
    /// Returns `None` if the name is not valid for this architecture.
    fn get(&self, name: &str) -> Option<RegValue>;

    /// Iterate all registers in display order.
    fn iter_entries(&self) -> Vec<RegEntry>;

    /// Architecture name for display (e.g., "ARM", "AVR", "RISC-V RV32").
    fn arch_name(&self) -> &'static str;

    /// Program counter as byte address.
    ///
    /// AVR converts word address to byte address (pc * 2).
    /// ARM and RISC-V return the byte address directly.
    fn pc_byte_addr(&self) -> u32;
}

/// Empty [`Registers`] stub for architectures without a register adapter.
/// Every `get()` returns `None` and
/// `iter_entries()` is empty, so the assertion DSL can run without panicking — a
/// `--assert 'r0 == 42'` will fail with "unknown variable 'r0'" rather
/// than crashing the process.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct UnimplementedRegisters {
    pub arch_name: &'static str,
}

impl Default for UnimplementedRegisters {
    /// Falls back to a non-empty `"Unimplemented"` `arch_name` so the
    /// snapshot CPU section always has a human-readable architecture
    /// label. Callers should override with a more specific string
    /// (e.g. `"RISC-V Hazard3 (stub)"`) when the CPU family is known.
    fn default() -> Self {
        Self {
            arch_name: "Unimplemented",
        }
    }
}

impl Registers for UnimplementedRegisters {
    fn get(&self, _name: &str) -> Option<RegValue> {
        None
    }
    fn iter_entries(&self) -> Vec<RegEntry> {
        Vec::new()
    }
    fn arch_name(&self) -> &'static str {
        self.arch_name
    }
    fn pc_byte_addr(&self) -> u32 {
        0
    }
}

/// Escape a string into a JSON string body (no surrounding quotes).
///
/// Board / register names are ASCII identifiers, but we still handle the
/// mandatory JSON escapes so a hostile string can't split the envelope.
pub(crate) fn push_json_str_escaped(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
}

/// LED state. Represents board-specific LED configuration.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LedStates {
    /// No user-visible LEDs on this board.
    None,
    /// Single on/off LED (Pico: GPIO25, Arduino UNO: D13/PB5).
    Single { on: bool },
    /// RGB LED, each channel on/off (XIAO RP2040: GPIO17/16/25, active-low).
    Rgb { red: bool, green: bool, blue: bool },
    /// Three independent indicators in board order (e.g. LD1, LD2, LD3).
    Independent([bool; 3]),
    /// Four independent indicators in board order.
    Quad([bool; 4]),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assert_dsl::MemWidth;
    use crate::time::Tick;

    /// Minimal `Registers` stub returning a fixed two-entry set for
    /// exercising `cpu_registers_to_json` and the CPU section shape.
    #[derive(Debug, serde::Serialize, serde::Deserialize)]
    struct TinyRegs;

    impl Registers for TinyRegs {
        fn get(&self, name: &str) -> Option<RegValue> {
            match name.to_ascii_lowercase().as_str() {
                "r0" => Some(RegValue::U32(0x11)),
                "sp" => Some(RegValue::U8(0x22)),
                _ => None,
            }
        }
        fn iter_entries(&self) -> Vec<RegEntry> {
            vec![
                RegEntry {
                    name: "r0",
                    value: RegValue::U32(0x11),
                },
                RegEntry {
                    name: "sp",
                    value: RegValue::U8(0x22),
                },
            ]
        }
        fn arch_name(&self) -> &'static str {
            "TinyISA"
        }
        fn pc_byte_addr(&self) -> u32 {
            0x2000_0100
        }
    }

    struct DummyBoard {
        tick: Tick,
        board: &'static str,
    }

    impl crate::board::BoardDebug for DummyBoard {
        fn cpu_registers(&self) -> Box<dyn Registers> {
            Box::new(TinyRegs)
        }
        fn read_memory(&self, _addr: u64, _width: MemWidth) -> Option<u64> {
            None
        }
    }
    impl crate::board_io::BoardSignals for DummyBoard {
        fn drain_uart_tx(&mut self, _index: u8) -> Vec<u8> {
            Vec::new()
        }
        fn led_states(&self) -> LedStates {
            LedStates::None
        }
        fn gpio_output_state(&self) -> GpioSnapshot {
            GpioSnapshot {
                output: 0,
                output_enable: 0,
                pin_count: 0,
            }
        }
    }
    impl Board for DummyBoard {
        fn load_elf(&mut self, _data: &[u8]) -> Result<LoadResult, String> {
            Err("stub".into())
        }
        fn step_one(&mut self) -> bool {
            false
        }
        fn run_until(&mut self, _limit: Tick) {}
        fn is_halted(&self) -> bool {
            false
        }
        fn halt_reason(&self) -> Option<&str> {
            None
        }
        fn current_tick(&self) -> Tick {
            self.tick
        }
        fn sys_clk_hz(&self) -> u64 {
            1
        }

        fn debug_summary(&self) -> String {
            String::new()
        }

        fn board_name(&self) -> &'static str {
            self.board
        }
    }

    fn dummy(board: &'static str, tick: u64) -> DummyBoard {
        DummyBoard {
            tick: Tick(tick),
            board,
        }
    }

    #[test]
    fn observation_defaults_to_unsupported() {
        let mut sys = dummy("stubby", 0);
        let mut obs = crate::exec_observe::RecordingObserver::default();
        assert_eq!(
            sys.step_one_observed(&mut obs),
            Err("execution observation is not supported on this board".into())
        );
        assert!(obs.events.is_empty());
    }

    #[test]
    fn fault_policy_defaults_to_unsupported() {
        let mut sys = dummy("stubby", 0);
        assert_eq!(sys.fault_policy(), None);
        assert!(sys.set_fault_policy(FaultPolicy::Deliver).is_err());
        assert!(sys.lockup_report().is_none());
        assert_eq!(FaultPolicy::default(), FaultPolicy::Deliver);
    }

    #[test]
    fn mmio_policy_defaults_to_strict_only() {
        let mut sys = dummy("stubby", 0);
        assert_eq!(sys.mmio_policy(), None);
        assert!(sys.lenient_mmio_warnings().is_empty());
        assert_eq!(sys.set_mmio_policy(MmioPolicy::Strict), Ok(()));
        assert_eq!(
            sys.set_mmio_policy(MmioPolicy::Lenient),
            Err("this board does not provide lenient MMIO semantics".to_string())
        );
    }

    #[test]
    fn lockup_report_display_includes_valid_fault_addresses() {
        let mut r = LockupReport {
            core: 1,
            cause: "BusFault(PRECISERR, BFAR=0x30000000)".into(),
            active_exception: 3,
            active_name: "HardFault".into(),
            pc: 0x2000_0100,
            cfsr: 0x8200,
            hfsr: 0x4000_0000,
            bfar: Some(0x3000_0000),
            mmfar: None,
        };
        assert_eq!(
            r.to_string(),
            "core1 lockup in HardFault (exception 3): BusFault(PRECISERR, BFAR=0x30000000) \
             at pc=0x20000100 CFSR=0x00008200 HFSR=0x40000000 BFAR=0x30000000"
        );
        r.bfar = None;
        r.mmfar = Some(0x1234);
        assert!(r.to_string().ends_with("HFSR=0x40000000 MMFAR=0x00001234"));
    }

    #[test]
    fn unimplemented_registers_default_has_non_empty_arch_name() {
        // Regression: `UnimplementedRegisters::default()` used to derive
        // `Default`, which left `arch_name` as `""`. Snapshots need a
        // human-readable label even for boards without a real register
        // file, so the manual `Default` impl now fills it with
        // `"Unimplemented"`.
        let regs = UnimplementedRegisters::default();
        assert!(
            !regs.arch_name().is_empty(),
            "UnimplementedRegisters::default().arch_name() must be non-empty"
        );
        assert_eq!(regs.arch_name(), "Unimplemented");
        // Explicit override path still works (used by RP2350 RISC-V stub).
        let overridden = UnimplementedRegisters {
            arch_name: "RISC-V Hazard3 (stub)",
        };
        assert_eq!(overridden.arch_name(), "RISC-V Hazard3 (stub)");
    }
}
