//! Board-level observation API for multi-architecture support.
//!
//! `BoardSystem` trait defines the common interface shared by CLI, WASM bridge,
//! and test harnesses. SoC internals are not exposed — only observable state.
//! See DESIGN.md §10.3.

use crate::assert_dsl::MemWidth;
use crate::exec_observe::ExecObserver;
pub use crate::lenient_mmio::MmioPolicy;
pub use crate::op_limits::{OpLimitPolicy, OpLimitWarning};
use crate::rtt_poller::RttCapability;
use crate::time::Tick;

/// Board-level system trait.
///
/// Implemented by board wrappers for RP2040, RP2350, and ATmega328P systems.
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
    /// boards without a DMA snapshot exporter (AVR and RP2040).
    /// RP2350 boards override to expose the 16-channel + IRQ view
    /// defined by `essiun_rp2350::snapshot::dma_snapshot_json`.
    ///
    /// Not a hot path — called ad hoc by Web UI / CLI inspectors.
    fn dma_snapshot_json(&self) -> String {
        "{}".to_string()
    }

    /// PIO state as a JSON string. Default: empty `"{}"`. RP2350 boards
    /// override to expose the 3 blocks × 4 SM view defined by
    /// `essiun_rp2350::snapshot::pio_snapshot_json`. Bulky `instr_mem`
    /// is intentionally excluded from the per-call snapshot.
    fn pio_snapshot_json(&self) -> String {
        "{}".to_string()
    }

    /// Canonical board name used in the debug snapshot envelope
    /// ([`BoardSystem::snapshot_all_json`]). Default `"unknown"`; each
    /// board overrides to return its selector string (`"pico"`,
    /// `"pico2"`, `"xiao-rp2040"`, `"xiao-rp2350"`, `"arduino-uno"`).
    fn board_name(&self) -> &'static str {
        "unknown"
    }

    /// Board capability descriptor packed into the debug snapshot
    /// envelope under `capabilities`. Default `"{}"` — boards that host
    /// SoC-specific peripherals worth advertising (RP2350 DMA/PIO
    /// counts) override to return a JSON object literal.
    ///
    /// Kept as `String` rather than a typed struct so `essiun-core`
    /// stays free of a `serde_json` dependency; the value must be a
    /// syntactically-valid JSON object body embedded verbatim in the
    /// envelope by [`BoardSystem::snapshot_all_json`].
    fn snapshot_capabilities_json(&self) -> String {
        "{}".to_string()
    }

    /// Integrated debug snapshot envelope.
    ///
    /// Produces a single JSON document combining every board-visible
    /// diagnostic surface: `board`, `capabilities`, `cpu`, `dma`, `pio`,
    /// `profile`, `schema_version`, `tick`. Keys are emitted in
    /// alphabetical order to match a `BTreeMap`-backed serialiser and
    /// keep byte-level golden tests stable; `schema_version` starts at
    /// `1` and future sections are added as optional fields.
    ///
    /// Not a hot path — hosts throttle calls (Web UI: 4 Hz via
    /// [`crate::rtt_poller`]-style interval-guard). The default
    /// composes existing accessors (`profile_json`,
    /// `dma_snapshot_json`, `pio_snapshot_json`, `cpu_registers`,
    /// `current_tick`, `board_name`, `snapshot_capabilities_json`) so
    /// no board needs to reimplement it just to get the envelope.
    ///
    /// # Sub-JSON validity is a convention, not a type (WF-G)
    ///
    /// The sections composed here (`snapshot_capabilities_json`,
    /// `dma_snapshot_json`, `pio_snapshot_json`, `profile_json`) are
    /// `String`s spliced in verbatim, so an override returning malformed
    /// JSON corrupts the whole envelope with nothing to stop it at the
    /// type level. That is guarded by tests over the assembled document
    /// rather than by the trait: per-board golden tests pin each board's
    /// envelope bytes, and (WF-H)
    /// `snapshot_all_json_is_valid_json_for_all_boards` in
    /// `web/bindings/src/bridge.rs` runs every board the Web UI can select
    /// through `serde_json` and asserts the top-level key set. That test
    /// lists the boards by name, so a new board must be added to its list
    /// (alongside the other per-board loops in that module) to be covered.
    ///
    /// Enforcing it structurally — returning a validated JSON value type
    /// instead of `String` — would mean pulling a JSON serialiser into
    /// `essiun-core`, which is deliberately kept free of `serde_json`
    /// (see [`BoardSystem::snapshot_capabilities_json`]). Revisit only if
    /// that dependency policy changes.
    fn snapshot_all_json(&self) -> String {
        let regs = self.cpu_registers();
        let cpu_json = cpu_registers_to_json(regs.as_ref());
        let mut s = String::with_capacity(256);
        s.push('{');
        // Alphabetical key order (matches serde_json's BTreeMap-backed Value).
        s.push_str("\"board\":\"");
        push_json_str_escaped(&mut s, self.board_name());
        s.push_str("\",\"capabilities\":");
        s.push_str(&self.snapshot_capabilities_json());
        s.push_str(",\"cpu\":");
        s.push_str(&cpu_json);
        s.push_str(",\"dma\":");
        s.push_str(&self.dma_snapshot_json());
        s.push_str(",\"pio\":");
        s.push_str(&self.pio_snapshot_json());
        s.push_str(",\"profile\":");
        s.push_str(&self.profile_json());
        s.push_str(",\"schema_version\":1,\"tick\":");
        s.push_str(&self.current_tick().0.to_string());
        s.push('}');
        s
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

    /// Load firmware bytes, auto-detecting board-appropriate formats.
    ///
    /// Default: ELF only (delegates to [`BoardSystem::load_elf`]). Boards
    /// with additional canonical formats override this — e.g. Arduino UNO
    /// accepts Intel HEX (`:` first byte). Host-specific formats that need
    /// extra parameters (raw binary + `--load-addr`, UF2) stay in the CLI.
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

/// Structured lockup information (see [`BoardSystem::lockup_report`]).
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
/// Lives in `essiun-core` (not `essiun-rp2040`) because board profiles
/// are SoC-agnostic — RP2350 boards need the same vocabulary without pulling in
/// the RP2040 SoC crate. `essiun_rp2040::board` re-exports it unchanged.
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
/// `BoardSystem` trait boundary. SoCs with >32 pins (RP2350: 48 GPIO) use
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

/// Board control API for external input injection.
///
/// Separate from `BoardSystem` (observation-only) to maintain clear responsibility.
/// CLI and WASM bridge use this to inject UART RX data, button presses, etc.
pub trait BoardControl {
    /// Inject a byte into UART RX. `index` selects the port (same as `drain_uart_tx`).
    ///
    /// The byte lands in the RX FIFO immediately and is visible to the very
    /// next firmware read. This is the deterministic, timing-free path used
    /// by fixtures and unit tests. Interactive hosts (web worker, CLI
    /// terminal) should prefer [`Self::push_uart_rx_paced`].
    fn push_uart_rx(&mut self, index: u8, byte: u8);

    /// Inject a byte into UART RX *at the configured line rate* (WF-E).
    ///
    /// The byte is placed on the peripheral's virtual RX wire and arrives in
    /// the RX FIFO one frame time later, computed from the baud registers the
    /// firmware programmed. Bytes pushed back-to-back are spaced one frame
    /// apart, so a bulk paste is delivered at the emulated line rate instead
    /// of all at once — all in virtual time, with no wall-clock involvement.
    ///
    /// The default implementation falls back to the immediate
    /// [`Self::push_uart_rx`], so boards without a paced model keep working.
    fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> UartRxAccept {
        self.push_uart_rx(index, byte);
        UartRxAccept::Accepted { due_tick: None }
    }

    fn push_uart_rx_paced_error(
        &mut self,
        _index: u8,
        _byte: u8,
        _error: crate::fault::UartLineError,
    ) -> UartRxAccept {
        UartRxAccept::UnsupportedError
    }

    /// Pin UART `index`'s paced RX arrival rate to `baud`, ignoring whatever
    /// the firmware programmed (`None` restores register-derived pacing).
    ///
    /// Intended for fixtures and deterministic replay, where the arrival
    /// cadence belongs to the scenario rather than to the firmware. Boards
    /// without a paced UART model ignore it (the default implementation).
    ///
    /// The override lives in peripheral state, and whether it survives
    /// [`BoardSystem::load_elf`] is **board-dependent**: the RP2350 boards
    /// and Arduino UNO replace the whole SoC there (so the override is
    /// lost), while the RP2040 boards load into the existing one (so it
    /// persists). The web bridge reconstructs for every board. Rather than
    /// rely on which side a board falls on, **set the override after
    /// loading firmware, not before.**
    fn set_uart_rx_baud_override(&mut self, _index: u8, _baud: Option<u32>) {}
}

/// Outcome of [`BoardControl::push_uart_rx_paced`].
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
    /// worker's warning banner (via `UartRxPushSummary`) — the CLI has no
    /// UART RX input path yet.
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

/// Empty [`Registers`] stub used by `Rp2350System::cpu_registers` when
/// core 0 is configured as RISC-V. Every `get()` returns `None` and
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

/// Serialise a [`Registers`] trait object to the CPU section of the
/// snapshot envelope: `{ "arch_name": …, "pc_byte_addr": …,
/// "registers": [ { "bit_width": …, "name": …, "value": … }, … ] }`.
///
/// Keys inside each register entry are alphabetical to match the
/// envelope's global ordering rule.
fn cpu_registers_to_json(regs: &dyn Registers) -> String {
    let mut s = String::with_capacity(64);
    s.push('{');
    s.push_str("\"arch_name\":\"");
    push_json_str_escaped(&mut s, regs.arch_name());
    s.push_str("\",\"pc_byte_addr\":");
    s.push_str(&regs.pc_byte_addr().to_string());
    s.push_str(",\"registers\":[");
    let entries = regs.iter_entries();
    for (i, entry) in entries.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str("{\"bit_width\":");
        s.push_str(&entry.value.bit_width().to_string());
        s.push_str(",\"name\":\"");
        push_json_str_escaped(&mut s, entry.name);
        s.push_str("\",\"value\":");
        s.push_str(&entry.value.as_u64().to_string());
        s.push('}');
    }
    s.push_str("]}");
    s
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
}

#[cfg(test)]
mod tests {
    //! Schema pin tests for the integrated debug snapshot envelope
    //! default implementation. Board-specific overrides are covered in
    //! their own crates.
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

    /// Minimal `BoardSystem` stub that lets us drive only the default
    /// `snapshot_all_json`.
    struct DummyBoard {
        tick: Tick,
        board: &'static str,
        profile: String,
        dma: String,
        pio: String,
        caps: String,
    }

    impl BoardSystem for DummyBoard {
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
        fn debug_summary(&self) -> String {
            String::new()
        }
        fn profile_json(&self) -> String {
            self.profile.clone()
        }
        fn dma_snapshot_json(&self) -> String {
            self.dma.clone()
        }
        fn pio_snapshot_json(&self) -> String {
            self.pio.clone()
        }
        fn board_name(&self) -> &'static str {
            self.board
        }
        fn snapshot_capabilities_json(&self) -> String {
            self.caps.clone()
        }
        fn cpu_registers(&self) -> Box<dyn Registers> {
            Box::new(TinyRegs)
        }
        fn read_memory(&self, _addr: u64, _width: MemWidth) -> Option<u64> {
            None
        }
    }

    fn dummy(board: &'static str, tick: u64) -> DummyBoard {
        DummyBoard {
            tick: Tick(tick),
            board,
            profile: "{\"total_steps\":0}".into(),
            dma: "{}".into(),
            pio: "{}".into(),
            caps: "{}".into(),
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
    fn snapshot_all_json_default_keys_are_alphabetical() {
        let sys = dummy("stubby", 7);
        let json = sys.snapshot_all_json();
        // Byte-prefix golden: locks the alphabetical BTreeMap-style order
        // so any accidental reorder (or optional field removal) shows up
        // here loudly. Sections use the stubbed values above.
        assert!(
            json.starts_with(
                r#"{"board":"stubby","capabilities":{},"cpu":{"arch_name":"TinyISA","pc_byte_addr":536871168,"registers":[{"bit_width":32,"name":"r0","value":17},{"bit_width":8,"name":"sp","value":34}]},"dma":{},"pio":{},"profile":{"total_steps":0},"schema_version":1,"tick":7"#
            ),
            "UI-5 envelope prefix drifted: {json}"
        );
        assert!(json.ends_with("}"), "envelope must be a single object");
    }

    #[test]
    fn snapshot_all_json_default_envelope_is_valid_json() {
        // No serde_json in core, so validate via a tiny hand-rolled
        // balance check — braces / quotes must round-trip.
        let sys = dummy("pico", 0);
        let json = sys.snapshot_all_json();
        let mut depth: i32 = 0;
        let mut in_str = false;
        let mut escape = false;
        for c in json.chars() {
            if escape {
                escape = false;
                continue;
            }
            if in_str {
                match c {
                    '\\' => escape = true,
                    '"' => in_str = false,
                    _ => {}
                }
                continue;
            }
            match c {
                '"' => in_str = true,
                '{' | '[' => depth += 1,
                '}' | ']' => depth -= 1,
                _ => {}
            }
            assert!(depth >= 0, "brace underflow at {c:?}: {json}");
        }
        assert_eq!(depth, 0, "unbalanced envelope: {json}");
    }

    #[test]
    fn cpu_section_wraps_bit_width_and_pc() {
        let sys = dummy("uno", 3);
        let json = sys.snapshot_all_json();
        assert!(json.contains(r#""arch_name":"TinyISA""#));
        assert!(json.contains(r#""pc_byte_addr":536871168"#));
        assert!(json.contains(r#""bit_width":32"#));
        assert!(json.contains(r#""bit_width":8"#));
        assert!(json.contains(r#""name":"r0""#));
        assert!(json.contains(r#""name":"sp""#));
    }

    #[test]
    fn board_name_escapes_special_chars() {
        // Board names are static in production, but the escape path must
        // still be exercised so a hostile future name can't split JSON.
        let mut sys = dummy("safe", 0);
        sys.board = "with\"quote";
        let json = sys.snapshot_all_json();
        assert!(
            json.contains(r#""board":"with\"quote""#),
            "quote must be escaped: {json}"
        );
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

    #[test]
    fn capabilities_section_embeds_verbatim() {
        let mut sys = dummy("pico2", 0);
        sys.caps = r#"{"dma_channels":16,"pio_blocks":3}"#.into();
        let json = sys.snapshot_all_json();
        assert!(
            json.contains(r#""capabilities":{"dma_channels":16,"pio_blocks":3}"#),
            "capabilities embedded verbatim: {json}"
        );
    }
}
