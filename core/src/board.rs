//! Board-level observation API for multi-architecture support.
//!
//! `BoardSystem` trait defines the common interface shared by CLI, WASM bridge,
//! and test harnesses. SoC internals are not exposed — only observable state.
//! See DESIGN.md §10.3.

use crate::assert_dsl::MemWidth;
use crate::rtt_poller::RttMemory;
use crate::time::Tick;

/// Board-level system trait.
///
/// Implementors: `PicoSystem`, `XiaoRp2040System`, (future) `ArduinoUnoSystem`.
/// SoC-specific internals (`soc()`, `soc_mut()`) are NOT part of this trait.
pub trait BoardSystem {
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

    /// Run until the given tick limit. Stops early on halt.
    fn run_until(&mut self, limit: Tick);

    /// Whether the system has halted.
    fn is_halted(&self) -> bool;

    /// Halt reason, if halted.
    fn halt_reason(&self) -> Option<&str>;

    /// Current virtual tick.
    fn current_tick(&self) -> Tick;

    /// System clock frequency in Hz. RP2040: 125MHz, ATmega328P: 16MHz.
    fn sys_clk_hz(&self) -> u64;

    /// Drain UART TX buffer. `index` selects the port.
    /// RP2040: 0=UART0, 1=UART1. ATmega328P: 0=USART0.
    /// Out-of-range index returns an empty Vec.
    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8>;

    /// Query LED states. Board-dependent LED configuration.
    fn led_states(&self) -> LedStates;

    /// GPIO output state snapshot (MCU pin number basis).
    fn gpio_output_state(&self) -> GpioSnapshot;

    /// Debug summary string (register dump, etc.). Format is architecture-dependent.
    fn debug_summary(&self) -> String;

    /// Profiling counters as a JSON string. Format is SoC-dependent.
    fn profile_json(&self) -> String;

    /// DMA controller state as a JSON string. Default: empty `"{}"` for
    /// boards without a DMA snapshot exporter (AVR, RP2040 today, RP2350
    /// stubs). RP2350 boards override to expose the 16-channel + IRQ view
    /// defined by [`essiun_rp2350::snapshot::dma_snapshot_json`].
    ///
    /// Not a hot path — called ad hoc by Web UI / CLI inspectors.
    fn dma_snapshot_json(&self) -> String {
        "{}".to_string()
    }

    /// PIO state as a JSON string. Default: empty `"{}"`. RP2350 boards
    /// override to expose the 3 blocks × 4 SM view defined by
    /// [`essiun_rp2350::snapshot::pio_snapshot_json`]. Bulky `instr_mem`
    /// is intentionally excluded from the per-call snapshot.
    fn pio_snapshot_json(&self) -> String {
        "{}".to_string()
    }

    /// CPU register snapshot as a trait object.
    ///
    /// Each architecture returns its own `Registers` implementation with
    /// native register widths preserved via `RegValue`. Only called for
    /// display/assertion (not a hot path). Unimplemented boards should
    /// use `todo!()` to fail loudly.
    fn cpu_registers(&self) -> Box<dyn Registers>;

    /// Read `width` bytes from `addr` as an unsigned integer (little-endian).
    ///
    /// Used by the Phase S-3 assertion DSL (`memory_u32[addr]` etc.) and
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

    /// Load firmware bytes, auto-detecting board-appropriate formats.
    ///
    /// Default: ELF only (delegates to [`BoardSystem::load_elf`]). Boards
    /// with additional canonical formats override this — e.g. Arduino UNO
    /// accepts Intel HEX (`:` first byte). Host-specific formats that need
    /// extra parameters (raw binary + `--load-addr`, UF2) stay in the CLI.
    fn load_firmware(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        self.load_elf(data)
    }

    /// RTT-capable memory access, if this board supports RTT polling.
    ///
    /// Default `None` (no RTT). RP2040 boards reuse their `DebugTarget`
    /// blanket impl; RP2350 boards return `&mut Rp2350System` which
    /// implements [`RttMemory`] directly. Used by hosts (CLI `--rtt`,
    /// web bridge) instead of downcasting to a concrete SoC type.
    fn rtt_memory(&mut self) -> Option<&mut dyn RttMemory> {
        None
    }

    /// SRAM range the RTT poller should scan / validate against on this
    /// board, paired with [`BoardSystem::rtt_memory`] as the RTT
    /// capability advertisement. Hosts pass the range into
    /// [`crate::rtt_poller::RttPollerConfig`] so symbol-driven discovery
    /// and the no-symbol SRAM scan both honor the SoC's real SRAM
    /// geometry.
    ///
    /// Default `None` — boards without an RTT memory accessor also do
    /// not need a scan range (Arduino UNO is the canonical example).
    /// RP2040 boards return `0x2000_0000..0x2004_2000` (264 KB); RP2350
    /// boards return `0x2000_0000..0x2008_2000` (520 KB) so RTT control
    /// blocks placed in the upper SRAM half are no longer silently
    /// dropped.
    fn rtt_scan_range(&self) -> Option<core::ops::Range<u32>> {
        None
    }
}

/// Firmware load result. Architecture-independent.
#[derive(Debug, Clone, PartialEq, Eq)]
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
/// `BoardSystem` trait boundary. SoCs with >32 pins (RP2350: 48 GPIO) use
/// `GpioSnapshot<u64>` directly.
#[derive(Debug, Clone, PartialEq, Eq)]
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

/// Board control API for external input injection.
///
/// Separate from `BoardSystem` (observation-only) to maintain clear responsibility.
/// CLI and WASM bridge use this to inject UART RX data, button presses, etc.
pub trait BoardControl {
    /// Inject a byte into UART RX. `index` selects the port (same as `drain_uart_tx`).
    fn push_uart_rx(&mut self, index: u8, byte: u8);
}

/// Register value with preserved width.
///
/// Each variant carries the native width of the register:
/// AVR GPRs are `U8`, AVR SP is `U16`, ARM/RISC-V GPRs are `U32`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
#[derive(Debug, Clone, Copy)]
pub struct RegEntry {
    pub name: &'static str,
    pub value: RegValue,
}

/// Architecture-independent CPU register access.
///
/// Each SoC crate implements this for its own register type (e.g.,
/// `ArmRegisters`, `AvrRegisters`). The trait provides uniform access
/// for display and Phase S-3 `--assert` DSL lookups without a central enum.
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

/// Empty [`Registers`] stub for boards whose CPU registers are not yet
/// implemented. Every `get()` returns `None`, `iter_entries()` returns
/// `vec![]`. Used by RP2350 board wrappers pending Phase R-1 so the
/// Phase S-3 assertion DSL can run against them without panicking — a
/// `--assert 'r0 == 42'` will fail with "unknown variable 'r0'" rather
/// than crashing the process.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnimplementedRegisters {
    pub arch_name: &'static str,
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

/// LED state. Represents board-specific LED configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedStates {
    /// No user-visible LEDs on this board.
    None,
    /// Single on/off LED (Pico: GPIO25, Arduino UNO: D13/PB5).
    Single { on: bool },
    /// RGB LED, each channel on/off (XIAO RP2040: GPIO17/16/25, active-low).
    Rgb { red: bool, green: bool, blue: bool },
}
