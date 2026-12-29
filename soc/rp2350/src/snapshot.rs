//! Point-in-time system state capture for test debugging (Phase R-2).
//!
//! Mirrors `mimop_rp2040::snapshot` but extends the CPU snapshot to
//! ARMv8-M (Cortex-M33):
//! - dual stack pointers (MSP / PSP) — already in `Registers`
//! - full xPSR encoding (APSR + IPSR + EPSR), including Q, GE, T, ITSTATE
//! - exception-mask register set (PRIMASK, BASEPRI, FAULTMASK)
//! - CONTROL with nPRIV / SPSEL / FPCA / SFPA
//! - reserved FPSCR slot for the future Cortex-M33 FPU (R-3)
//!
//! Secure-state shadow registers (PSP_S/PSP_NS, MSPLIM, …) belong to
//! TrustZone-M (Phase R-5) and are intentionally **out of scope** here.
//!
//! Each core carries registers for its selected architecture.

use mimop_core::board::{RegEntry, RegValue, Registers as BoardRegisters};
use mimop_core::time::Tick;
use mimop_rp_common::dma::DmaChannelSnapshot;
use mimop_rp_common::gpio::GpioState;
use mimop_rp_common::pio::block::{PioBlockV1 as PioBlock, PioSmSnapshot};

use crate::cpu::state::{Apsr, CpuState, ExecMode, Registers};
use crate::system::{CpuCore, Rp2350System};

/// ARMv8-M (Cortex-M33) CPU register snapshot.
///
/// Captures every architectural register a debugger / replay layer
/// needs to reconstruct the visible processor state, while staying
/// `Clone + PartialEq` so tests can compare snapshots directly.
///
/// SCS registers are not part of it (CPACR, CFSR, ...), and that includes
/// the lazy FP state (FPCCR.LSPACT and its capture bits, FPCAR): while
/// LSPACT = 1 the captured S0-S15 / FPSCR still belong to the background
/// context whose save is deferred, which the snapshot does not show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuSnapshot {
    /// R0-R12 general-purpose registers.
    pub r: [u32; 13],
    /// Main stack pointer (banked).
    pub sp_main: u32,
    /// Process stack pointer (banked).
    pub sp_process: u32,
    /// R14 / Link Register.
    pub lr: u32,
    /// R15 / Program Counter (current instruction address).
    pub pc: u32,
    /// APSR flags (N, Z, C, V, Q, `GE[3:0]`).
    pub apsr: Apsr,
    /// Full xPSR encoding (APSR + IPSR + EPSR) as the architecture
    /// presents it on exception entry. T bit and ITSTATE bits are
    /// included so a snapshot uniquely identifies the EPSR view.
    pub xpsr: u32,
    /// ITSTATE byte (`EPSR[26:25]` and `EPSR[15:10]` joined).
    pub it_state: u8,
    /// PRIMASK: when set, blocks all exceptions of configurable priority.
    pub primask: bool,
    /// BASEPRI: blocks exceptions of priority ≥ BASEPRI (upper 4 bits
    /// used on RP2350; 0 = disabled).
    pub basepri: u8,
    /// FAULTMASK: blocks all exceptions except NMI.
    pub faultmask: bool,
    /// CONTROL register: bit0 nPRIV, bit1 SPSEL, bit2 FPCA, bit3 SFPA.
    pub control: u8,
    /// Thread vs Handler mode.
    pub mode: ExecMode,
    /// FPv5-SP single-precision register file S0-S31 (raw bit-patterns).
    /// All zero until FPU instructions write them (FPU step F1+).
    pub s: [u32; 32],
    /// FPSCR — floating-point status and control register. Reflects the
    /// live `Registers.fpscr`; 0 at reset (FPU PoC step F0).
    pub fpscr: u32,
}

impl CpuSnapshot {
    /// Active stack pointer following ARMv8-M selection rules:
    /// Handler mode → MSP; Thread mode → CONTROL.SPSEL picks PSP/MSP.
    pub fn sp(&self) -> u32 {
        if self.mode == ExecMode::Handler || self.control & 0x02 == 0 {
            self.sp_main
        } else {
            self.sp_process
        }
    }

    /// CONTROL.nPRIV — true when Thread mode runs unprivileged.
    pub fn npriv(&self) -> bool {
        self.control & 0x01 != 0
    }

    /// CONTROL.SPSEL — true when Thread mode uses the process stack.
    pub fn spsel(&self) -> bool {
        self.control & 0x02 != 0
    }

    /// CONTROL.FPCA — true when an FPU context is active on the stack.
    pub fn fpca(&self) -> bool {
        self.control & 0x04 != 0
    }

    /// IPSR exception number field (`xPSR[8:0]`).
    /// Always 0 until the NVIC / exception model lands on RP2350.
    pub fn exception_number(&self) -> u16 {
        (self.xpsr & 0x1FF) as u16
    }
}

impl From<&Registers> for CpuSnapshot {
    fn from(reg: &Registers) -> Self {
        Self {
            r: reg.r[..13].try_into().unwrap(),
            sp_main: reg.sp_main(),
            sp_process: reg.sp_process(),
            lr: reg.lr(),
            pc: reg.pc(),
            apsr: reg.apsr,
            xpsr: reg.xpsr(),
            it_state: reg.it_state,
            primask: reg.primask,
            basepri: reg.basepri,
            faultmask: reg.faultmask,
            control: reg.control(),
            mode: reg.mode(),
            s: reg.s,
            fpscr: reg.fpscr,
        }
    }
}

impl From<&CpuState> for CpuSnapshot {
    fn from(cpu: &CpuState) -> Self {
        CpuSnapshot::from(&cpu.reg)
    }
}

/// Hazard3 integer and trap registers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RiscVSnapshot {
    pub x: [u32; 32],
    pub pc: u32,
    pub mepc: u32,
    pub mcause: u32,
}

impl From<&mimop_hazard3::Hart> for RiscVSnapshot {
    fn from(h: &mimop_hazard3::Hart) -> Self {
        Self {
            x: std::array::from_fn(|i| h.reg(i)),
            pc: h.pc(),
            mepc: h.csr_read_debug(0x341).unwrap(),
            mcause: h.csr_read_debug(0x342).unwrap(),
        }
    }
}

impl BoardRegisters for RiscVSnapshot {
    fn arch_name(&self) -> &'static str {
        "RISC-V Hazard3"
    }
    fn pc_byte_addr(&self) -> u32 {
        self.pc
    }
    fn get(&self, name: &str) -> Option<RegValue> {
        let name = name.to_ascii_lowercase();
        if let Some(i) = name.strip_prefix('x') {
            return self
                .x
                .get(i.parse::<usize>().ok()?)
                .copied()
                .map(RegValue::U32);
        }
        if name == "fp" {
            return Some(RegValue::U32(self.x[8]));
        }
        self.iter_entries()
            .into_iter()
            .find(|r| r.name == name)
            .map(|r| r.value)
    }
    fn iter_entries(&self) -> Vec<RegEntry> {
        const ABI: [&str; 32] = [
            "zero", "ra", "sp", "gp", "tp", "t0", "t1", "t2", "s0", "s1", "a0", "a1", "a2", "a3",
            "a4", "a5", "a6", "a7", "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9", "s10", "s11",
            "t3", "t4", "t5", "t6",
        ];
        ABI.into_iter()
            .zip(self.x)
            .chain([
                ("pc", self.pc),
                ("mepc", self.mepc),
                ("mcause", self.mcause),
            ])
            .map(|(name, value)| RegEntry {
                name,
                value: RegValue::U32(value),
            })
            .collect()
    }
}

/// Per-core snapshot.
///
/// `large_enum_variant` allowed: the ARM variant carries a `CpuSnapshot`
/// that grew past clippy's threshold once the FPv5-SP S0-S31 register file
/// (128 bytes) was added (FPU PoC step F0). Boxing is out of scope for the
/// FPU foundation step (mirrors the `CpuCore` decision in system.rs).
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum CoreSnapshot {
    /// ARM Cortex-M33 core slot.
    Arm {
        cpu: CpuSnapshot,
        wfe_requested: bool,
        sev_requested: bool,
        /// Double-precision coprocessor registers: `[0]` = CP4 (Secure)
        /// instance, `[1]` = CP5 (Non-secure) instance (`cpu::dcp`).
        dcp: [crate::cpu::dcp::DcpState; 2],
        /// Local exclusive monitor (`Some` = Exclusive Access state with
        /// the tagged address + size). Architectural hidden state: two
        /// systems differing only here diverge on the next STREX. The
        /// global monitor lives in [`Snapshot::global_monitor`].
        local_monitor: Option<crate::cpu::state::ExclusiveTag>,
    },
    RiscV(RiscVSnapshot),
}

impl CoreSnapshot {
    /// Convenience accessor for the ARM CPU snapshot, if this core is ARM.
    pub fn as_arm(&self) -> Option<&CpuSnapshot> {
        match self {
            CoreSnapshot::Arm { cpu, .. } => Some(cpu),
            CoreSnapshot::RiscV(_) => None,
        }
    }

    fn capture(core: &CpuCore) -> Self {
        match core {
            CpuCore::Arm(cpu) => CoreSnapshot::Arm {
                cpu: CpuSnapshot::from(cpu),
                wfe_requested: cpu.wfe_requested,
                sev_requested: cpu.sev_requested,
                dcp: cpu.coproc.dcp,
                local_monitor: cpu.local_monitor,
            },
            CpuCore::RiscV(h) => CoreSnapshot::RiscV(h.as_ref().into()),
        }
    }
}

/// Compact, read-only DMA controller snapshot for RP2350 (16 channels).
///
/// UI-2 captures the per-channel state plus the four IRQ masked-status
/// registers (INTS0/1/2/3) and the raw INTR vector so a recorder can
/// diff a tick-by-tick view of DMA activity. Bulky DMA TIMER0..3 / SNIFF
/// registers are intentionally excluded — they live behind dedicated
/// MMIO reads when needed and rarely change per tick.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DmaSnapshot {
    /// Per-channel state (channel 0..16).
    pub channels: [DmaChannelSnapshot; 16],
    /// Raw INTR (W1C, per-channel completion flags).
    pub intr: u32,
    /// Masked status for IRQ 0..3 (`[INTS0, INTS1, INTS2, INTS3]`).
    pub ints: [u32; 4],
    /// The last completed bus write affects E5 abort and E8 zero-count chains.
    pub last_writer: Option<u8>,
    /// Pending DMA phases affect completion and retrigger timing.
    pub settle: mimop_rp_common::dma::DmaSettleState,
}

/// Per-PIO-block snapshot used inside [`PioSnapshot`].
///
/// CTRL/FSTAT/FLEVEL/INTR/IRQ0_INTS/IRQ1_INTS are read through the
/// public `PioBlock::read_reg` so the encoding matches the MMIO view
/// firmware would see. `gpio_out` / `gpio_oe` are the **PIO-only**
/// pre-FUNCSEL outputs (distinct from `Snapshot::gpio` which is the
/// resolved post-mux view).
///
/// Deliberately omitted from this compact view (read directly via
/// `PioBlock::read_reg` when needed): the RP2350-only `GPIOBASE` (0x168)
/// and `RXFx_PUTGETy` mailbox (0x128..0x164), and `INSTR_MEM` (32 × u16
/// per block — see `PioSnapshot` for the latter's rationale). These are
/// rare-touch state whose per-tick cost in `SnapshotRecorder` would dwarf
/// the rest of the snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PioBlockSnapshot {
    /// System pin corresponding to bit zero of the block-relative pad words.
    pub gpiobase: u8,
    /// `CTRL` register (SM_ENABLE bits + restart bits seen as 0 on read).
    pub ctrl: u32,
    /// `FSTAT` register (TX/RX full/empty flags per SM).
    pub fstat: u32,
    /// `FLEVEL` register (TX/RX levels per SM packed nibble).
    pub flevel: u32,
    /// `INTR` raw interrupt status (8 IRQ flags + SM IRQ bits).
    pub intr: u32,
    /// `IRQ0_INTS` masked status (INTR & INTE0 | INTF0).
    pub ints0: u32,
    /// `IRQ1_INTS` masked status.
    pub ints1: u32,
    /// Per-SM snapshots (SM0..SM3).
    pub sms: [PioSmSnapshot; 4],
    /// Pre-FUNCSEL GPIO output values driven by this block.
    pub gpio_out: u32,
    /// Pre-FUNCSEL GPIO output enables driven by this block.
    pub gpio_oe: u32,
}

impl PioBlockSnapshot {
    fn capture(block: &PioBlock) -> Self {
        let map = mimop_rp_common::pio::RP2350_PIO_MAP;
        Self {
            // CTRL/FSTAT/FLEVEL live at fixed offsets shared by RP2040/RP2350.
            ctrl: block.read_reg(0x000),
            fstat: block.read_reg(0x004),
            flevel: block.read_reg(0x00C),
            // INTR family offsets shift on RP2350; consult the regmap.
            intr: block.read_reg(map.intr),
            ints0: block.read_reg(map.irq0_ints),
            ints1: block.read_reg(map.irq1_ints),
            sms: [
                block.sm_snapshot(0),
                block.sm_snapshot(1),
                block.sm_snapshot(2),
                block.sm_snapshot(3),
            ],
            gpiobase: block.gpiobase(),
            gpio_out: block.gpio_out(),
            gpio_oe: block.gpio_oe(),
        }
    }
}

/// Compact PIO snapshot for the three RP2350 PIO blocks (PIO0/1/2).
///
/// `instr_mem` (32×u16 per block) is **not** captured here to keep the
/// per-tick Snapshot size bounded; firmware that needs the program can
/// read it on demand via the regular MMIO path or a future UI-3+ probe.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PioSnapshot {
    pub blocks: [PioBlockSnapshot; 3],
}

impl PioSnapshot {
    fn capture(sys: &Rp2350System) -> Self {
        Self {
            blocks: [
                PioBlockSnapshot::capture(&sys.periph.pio0),
                PioBlockSnapshot::capture(&sys.periph.pio1),
                PioBlockSnapshot::capture(&sys.periph.pio2),
            ],
        }
    }
}

/// HSTX state (R-4 HSTX step A): the MMIO-visible CSR and FIFO STAT, the
/// expander state, the current pad levels and the full internal datapath
/// (BITx / EXPAND_*, FIFO contents, output shift register, clock
/// generator phase, expander registers), so two systems whose HSTX
/// datapaths differ mid-flight produce different snapshots. The per-cycle
/// output stream is the opt-in `Hstx` sample trace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HstxSnapshot {
    /// `HSTX_CTRL.CSR`.
    pub csr: u32,
    /// `HSTX_FIFO.STAT` (LEVEL / FULL / EMPTY / WOF).
    pub fifo_stat: u32,
    /// Command expander state.
    pub expander: crate::hstx::ExpanderState,
    /// First-half-cycle output byte (bit i = GPIO 12+i).
    pub pad_p: u8,
    /// End-of-cycle output byte (what the pads show).
    pub pad_n: u8,
    /// Full internal datapath state.
    pub datapath: crate::hstx::HstxDatapathState,
}

impl HstxSnapshot {
    fn capture(h: &crate::hstx::Hstx) -> Self {
        Self {
            csr: h.read_ctrl(0x00),
            fifo_stat: h.read_fifo(0x0),
            expander: h.expander_state(),
            pad_p: h.pad_p(),
            pad_n: h.pad_n(),
            datapath: h.datapath_state(),
        }
    }
}

/// Per-core redundancy coprocessor (RCP, CP7) state. The salt value itself
/// is deliberately not captured (only whether it is valid): snapshots end
/// up in dumps and fixtures, and the salt is the one secret the RCP holds.
/// Note `prng` is seeded from `salt[63:40]` on the salt write, so right after
/// salting it reveals those 24 bits (the delay seed, not the canary bits
/// `salt[39:0]`); it then diverges as the PRNG steps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RcpSnapshot {
    pub salt_valid: bool,
    /// 8-bit sequence counter.
    pub count: u8,
    /// 24-bit delay PRNG state.
    pub prng: u32,
}

impl RcpSnapshot {
    fn capture(core: &crate::cpu::rcp::RcpCoreState) -> Self {
        Self {
            salt_valid: core.salt_valid,
            count: core.count,
            prng: core.prng,
        }
    }
}

/// One core's SysTick (SYST_CSR / RVR / CVR) as of the capture tick.
///
/// Taken from a copy advanced to the capture tick
/// ([`crate::systick::SysTick::view_at`]), so CVR and COUNTFLAG are exact
/// rather than "as of the last lazy advance", and capturing neither
/// advances the live counter nor clears COUNTFLAG. `pendst` is
/// ICSR.PENDSTSET, including a TICKINT pend the copy's advance would raise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SysTickSnapshot {
    pub csr: u32,
    pub rvr: u32,
    pub cvr: u32,
    pub pendst: bool,
}

impl SysTickSnapshot {
    fn capture(scs: &crate::scs::Scs, now: Tick) -> Self {
        use crate::systick::{SYST_CSR, SYST_CVR, SYST_RVR};
        let (view, fired) = scs.systick.view_at(now.0);
        Self {
            csr: view.peek(SYST_CSR),
            rvr: view.peek(SYST_RVR),
            cvr: view.peek(SYST_CVR),
            pendst: scs.pendst_set() || (fired && view.tickint()),
        }
    }
}

/// System-level snapshot for the RP2350.
///
/// Captures both core slots, resolved GPIO, halt status, optional
/// memory probes, and compact DMA + PIO peripheral state. NVIC / TIMER
/// state remains future work for later R-steps.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub label: String,
    pub tick: Tick,
    /// Construction-time silicon selection affects SYSINFO and ROM reads.
    pub variant: crate::errata::ChipVariant,
    /// Resolved errata affect later peripheral behaviour.
    pub errata: crate::errata::ErrataSet,
    /// Complete APB system-control state, including oscillator timing and leniency bits.
    pub sysctrl: crate::sysctrl::SysCtrl,
    pub core0: CoreSnapshot,
    pub core1: CoreSnapshot,
    pub gpio: GpioState,
    pub halted: bool,
    pub halt_reason: Option<String>,
    /// Memory probes captured at snapshot time: `(address, value)` pairs.
    /// `None` means the address was unreadable through the bus (e.g.,
    /// outside SRAM / ROM / XIP).
    pub probes: Vec<(u32, Option<u32>)>,
    /// DMA controller state (16 channels + IRQ vectors). See
    /// [`DmaSnapshot`] for what is included.
    pub dma: DmaSnapshot,
    /// PIO0/1/2 block + per-SM state. See [`PioSnapshot`] for scope.
    pub pio: PioSnapshot,
    /// RCP state of core 0 / core 1 (salt value excluded).
    pub rcp: [RcpSnapshot; 2],
    /// HSTX state. See [`HstxSnapshot`] for scope.
    pub hstx: HstxSnapshot,
    /// Global exclusive monitor reservations (hidden state: two systems
    /// differing only here diverge on the next STREX).
    pub global_monitor: crate::exclusive::GlobalMonitor,
    /// Hidden IMAGE_DEF target used by the next watchdog flash boot.
    pub boot_target: Option<crate::image_def::BootTarget>,
    /// SIO SPINLOCK_ST (bit n = spinlock n claimed).
    pub spinlocks: u32,
    /// Per-core SysTick (core 0, core 1). See [`SysTickSnapshot`].
    pub systick: [SysTickSnapshot; 2],
    /// Per-core WFE sleep (waiting for the event register).
    pub wfe_sleeping: [bool; 2],
    /// Per-core WFI sleep (waiting for a WFI wakeup event). Tells a
    /// sleeping core apart from one spinning at the same PC.
    pub wfi_sleeping: [bool; 2],
    /// Latched RCP fault (held as an NMI on both cores until reset).
    pub rcp_fault: Option<crate::cpu::rcp::RcpFaultKind>,
}

impl Snapshot {
    /// CPU snapshot of core0 if it is ARM, otherwise `None`.
    pub fn cpu0(&self) -> Option<&CpuSnapshot> {
        self.core0.as_arm()
    }

    /// CPU snapshot of core1 if it is ARM, otherwise `None`.
    pub fn cpu1(&self) -> Option<&CpuSnapshot> {
        self.core1.as_arm()
    }
}

/// Capture the DMA controller state into a [`DmaSnapshot`].
///
/// Free function rather than `impl DmaSnapshot::capture` because it needs
/// the const-generic `DmaControllerN<16>` channel count baked into the
/// `[DmaChannelSnapshot; 16]` array literal, which is awkward to express
/// generically.
fn capture_dma(sys: &Rp2350System) -> DmaSnapshot {
    let dma = &sys.dma;
    let channels = std::array::from_fn(|i| dma.channel_snapshot(i));
    DmaSnapshot {
        channels,
        intr: dma.intr_raw(),
        ints: [dma.ints0(), dma.ints1(), dma.ints2(), dma.ints3()],
        last_writer: dma.last_writer(),
        settle: dma.settle_state(),
    }
}

/// Capture the DMA controller state and serialise it to a compact JSON
/// string for host-side consumers (Web UI, CLI inspector).
///
/// UI-3 chose `serde_json::json!` over a hand-written formatter so the
/// hierarchical schema (`channels[16] / intr / ints[4]`) stays free of
/// escape/comma drift and bool-vs-number bugs. The shape follows
/// `DmaSnapshot` field-for-field with snake_case keys — Web UIs are
/// responsible for any hex formatting / pretty-printing.
pub fn dma_snapshot_json(sys: &Rp2350System) -> String {
    let snap = capture_dma(sys);
    let channels: Vec<serde_json::Value> = snap
        .channels
        .iter()
        .map(|ch| {
            serde_json::json!({
                "read_addr": ch.read_addr,
                "write_addr": ch.write_addr,
                "trans_count": ch.trans_count,
                "ctrl": ch.ctrl,
                "busy": ch.busy,
                "en": ch.en,
                "remaining": ch.remaining,
            })
        })
        .collect();
    serde_json::json!({
        "channels": channels,
        "intr": snap.intr,
        "ints": snap.ints,
    })
    .to_string()
}

/// Capture the PIO0/1/2 block + per-SM state and serialise it to JSON.
///
/// Mirrors [`PioSnapshot`] (3 blocks, 4 SMs each). `instr_mem` is
/// intentionally omitted, matching the in-memory snapshot scope; a
/// future `pio_program_json(block)` endpoint can expose it on demand.
pub fn pio_snapshot_json(sys: &Rp2350System) -> String {
    let snap = PioSnapshot::capture(sys);
    let blocks: Vec<serde_json::Value> = snap
        .blocks
        .iter()
        .map(|blk| {
            let sms: Vec<serde_json::Value> = blk
                .sms
                .iter()
                .map(|sm| {
                    serde_json::json!({
                        "pc": sm.pc,
                        "clkdiv": sm.clkdiv,
                        "execctrl": sm.execctrl,
                        "shiftctrl": sm.shiftctrl,
                        "pinctrl": sm.pinctrl,
                        "enabled": sm.enabled,
                        "tx_level": sm.tx_level,
                        "rx_level": sm.rx_level,
                    })
                })
                .collect();
            serde_json::json!({
                "ctrl": blk.ctrl,
                "fstat": blk.fstat,
                "flevel": blk.flevel,
                "intr": blk.intr,
                "ints0": blk.ints0,
                "ints1": blk.ints1,
                "gpiobase":blk.gpiobase,
                "gpio_out": blk.gpio_out,
                "gpio_oe": blk.gpio_oe,
                "sms": sms,
            })
        })
        .collect();
    serde_json::json!({ "blocks": blocks }).to_string()
}

/// Records snapshots during test execution.
///
/// Separate from `TraceRecorder` (which records external I/O events) —
/// snapshots are a debugging aid for asserting on internal CPU state.
#[derive(Default)]
pub struct SnapshotRecorder {
    snapshots: Vec<Snapshot>,
}

impl SnapshotRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Capture a snapshot of the current system state.
    pub fn capture(&mut self, sys: &Rp2350System, label: &str) {
        self.capture_with_probes(sys, label, &[]);
    }

    /// Capture a snapshot with memory probes.
    ///
    /// Each probe address is read as a little-endian 32-bit word. `None`
    /// is recorded for addresses outside readable bus regions.
    pub fn capture_with_probes(&mut self, sys: &Rp2350System, label: &str, probe_addrs: &[u32]) {
        let probes: Vec<(u32, Option<u32>)> = probe_addrs
            .iter()
            .map(|&addr| {
                let lo = sys.read_memory_u64(addr as u64, mimop_core::assert_dsl::MemWidth::U32);
                (addr, lo.map(|v| v as u32))
            })
            .collect();

        self.snapshots.push(Snapshot {
            label: label.to_string(),
            tick: sys.current_tick(),
            variant: sys.variant(),
            errata: *sys.errata(),
            sysctrl: sys.periph.sysctrl.clone(),
            core0: CoreSnapshot::capture(&sys.core0),
            core1: CoreSnapshot::capture(&sys.core1),
            gpio: sys.resolved_gpio.clone(),
            halted: sys.is_halted(),
            halt_reason: sys.halt_reason().map(|s| s.to_string()),
            probes,
            dma: capture_dma(sys),
            pio: PioSnapshot::capture(sys),
            rcp: sys.rcp.cores.each_ref().map(RcpSnapshot::capture),
            hstx: HstxSnapshot::capture(&sys.periph.hstx),
            global_monitor: sys.global_monitor.clone(),
            boot_target: sys.boot_target,
            spinlocks: sys.periph.sio.spinlock_state(),
            systick: [
                SysTickSnapshot::capture(&sys.scs0, sys.current_tick()),
                SysTickSnapshot::capture(&sys.scs1, sys.current_tick()),
            ],
            wfe_sleeping: [sys.is_wfe_sleeping(0), sys.is_wfe_sleeping(1)],
            wfi_sleeping: [sys.is_wfi_sleeping(0), sys.is_wfi_sleeping(1)],
            rcp_fault: sys.rcp_fault(),
        });
    }

    pub fn len(&self) -> usize {
        self.snapshots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }

    pub fn all(&self) -> &[Snapshot] {
        &self.snapshots
    }

    pub fn find_first(&self, label: &str) -> Option<&Snapshot> {
        self.snapshots.iter().find(|s| s.label == label)
    }

    pub fn find_last(&self, label: &str) -> Option<&Snapshot> {
        self.snapshots.iter().rev().find(|s| s.label == label)
    }

    pub fn find_all(&self, label: &str) -> Vec<&Snapshot> {
        self.snapshots.iter().filter(|s| s.label == label).collect()
    }

    /// Human-readable dump useful for `dbg!`-style debugging.
    pub fn dump(&self) -> String {
        let mut out = String::new();
        for (i, snap) in self.snapshots.iter().enumerate() {
            out.push_str(&format!(
                "[{}] \"{}\" tick={} halted={}\n",
                i, snap.label, snap.tick.0, snap.halted
            ));
            for (name, core) in [("core0", &snap.core0), ("core1", &snap.core1)] {
                match core {
                    CoreSnapshot::Arm {
                        cpu,
                        wfe_requested,
                        sev_requested,
                        ..
                    } => {
                        out.push_str(&format!(
                            "  {}: PC={:#010x} SP={:#010x} LR={:#010x} mode={:?}\n",
                            name,
                            cpu.pc,
                            cpu.sp(),
                            cpu.lr,
                            cpu.mode,
                        ));
                        out.push_str(&format!(
                            "    R0-R3: [{:#010x}, {:#010x}, {:#010x}, {:#010x}]\n",
                            cpu.r[0], cpu.r[1], cpu.r[2], cpu.r[3]
                        ));
                        out.push_str(&format!(
                            "    xPSR={:#010x} CONTROL={:#04x} PRIMASK={} BASEPRI={:#04x} FAULTMASK={}\n",
                            cpu.xpsr, cpu.control, cpu.primask, cpu.basepri, cpu.faultmask,
                        ));
                        if *wfe_requested || *sev_requested {
                            out.push_str(&format!(
                                "    wfe_requested={} sev_requested={}\n",
                                wfe_requested, sev_requested
                            ));
                        }
                    }
                    CoreSnapshot::RiscV(regs) => {
                        out.push_str(&format!("  {name}: RISC-V"));
                        for r in regs.iter_entries() {
                            out.push_str(&format!(" {}={:#010x}", r.name, r.value.as_u64()));
                        }
                        out.push('\n');
                    }
                }
            }
            out.push_str(&format!(
                "  GPIO: out={:#010x} oe={:#010x} in={:#010x}\n",
                snap.gpio.out(),
                snap.gpio.oe(),
                snap.gpio.input()
            ));
            for i in 0..2 {
                if snap.wfe_sleeping[i] || snap.wfi_sleeping[i] {
                    out.push_str(&format!(
                        "  core{} sleeping: wfe={} wfi={}\n",
                        i, snap.wfe_sleeping[i], snap.wfi_sleeping[i]
                    ));
                }
            }
            if let Some(kind) = snap.rcp_fault {
                out.push_str(&format!("  rcp_fault: {:?} (NMI held until reset)\n", kind));
            }
            for (i, st) in snap.systick.iter().enumerate() {
                if *st != SysTickSnapshot::default() {
                    out.push_str(&format!(
                        "  SysTick{}: CSR={:#010x} RVR={} CVR={} PENDST={}\n",
                        i, st.csr, st.rvr, st.cvr, st.pendst
                    ));
                }
            }
            for (addr, val) in &snap.probes {
                match val {
                    Some(v) => out.push_str(&format!("  probe[{:#010x}] = {:#010x}\n", addr, v)),
                    None => out.push_str(&format!("  probe[{:#010x}] = <unreadable>\n", addr)),
                }
            }
            if let Some(reason) = &snap.halt_reason {
                out.push_str(&format!("  halt_reason: {}\n", reason));
            }
        }
        out
    }
}

impl std::ops::Index<usize> for SnapshotRecorder {
    type Output = Snapshot;
    fn index(&self, index: usize) -> &Self::Output {
        &self.snapshots[index]
    }
}

impl std::ops::Index<&str> for SnapshotRecorder {
    type Output = Snapshot;
    fn index(&self, label: &str) -> &Self::Output {
        self.find_first(label)
            .unwrap_or_else(|| panic!("no snapshot with label \"{}\"", label))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::{Arch, ArchSel};

    fn arm_cpu(sys: &mut Rp2350System) -> &mut CpuState {
        match &mut sys.core0 {
            CpuCore::Arm(cpu) => cpu,
            CpuCore::RiscV(_) => panic!("core0 is RISC-V"),
        }
    }

    // ---- CpuSnapshot conversion ----

    #[test]
    fn cpu_snapshot_from_registers_copies_all_fields() {
        let mut reg = Registers::default();
        for (i, r) in reg.r[..13].iter_mut().enumerate() {
            *r = (i as u32) * 0x11;
        }
        reg.set_sp_main(0x2008_0000);
        reg.set_sp_process(0x2007_F000);
        reg.set_lr(0xFFFF_FFF9);
        reg.set_pc(0x1000_0100);
        reg.apsr = Apsr {
            n: true,
            z: false,
            c: true,
            v: false,
            q: true,
            ge: 0b1010,
            ..Default::default()
        };
        reg.primask = true;
        reg.basepri = 0x20;
        reg.faultmask = true;
        reg.set_control(0b1011); // nPRIV | SPSEL | SFPA
        reg.set_mode(ExecMode::Thread);
        reg.it_state = 0xA5;
        reg.s[0] = 0x7FC0_0001; // NaN payload — must survive bit-exact
        reg.s[31] = 0xDEAD_BEEF;
        reg.fpscr = 1 << 31; // FPSCR.N

        let snap = CpuSnapshot::from(&reg);

        assert_eq!(snap.r, reg.r[..13]);
        assert_eq!(snap.sp_main, 0x2008_0000);
        assert_eq!(snap.sp_process, 0x2007_F000);
        assert_eq!(snap.lr, 0xFFFF_FFF9);
        assert_eq!(snap.pc, 0x1000_0100);
        assert_eq!(snap.apsr, reg.apsr);
        assert_eq!(snap.xpsr, reg.xpsr());
        assert_eq!(snap.it_state, 0xA5);
        assert!(snap.primask);
        assert_eq!(snap.basepri, 0x20);
        assert!(snap.faultmask);
        assert_eq!(snap.control, 0b1011);
        assert_eq!(snap.mode, ExecMode::Thread);
        assert_eq!(snap.s, reg.s);
        assert_eq!(snap.s[0], 0x7FC0_0001);
        assert_eq!(snap.s[31], 0xDEAD_BEEF);
        assert_eq!(snap.fpscr, 1 << 31);
    }

    #[test]
    fn fpu_state_defaults_to_zero_in_snapshot() {
        let snap = CpuSnapshot::from(&Registers::default());
        assert_eq!(snap.s, [0u32; 32]);
        assert_eq!(snap.fpscr, 0);
    }

    #[test]
    fn fpu_state_round_trips_through_system_snapshot() {
        let mut sys = Rp2350System::new();
        {
            let cpu = arm_cpu(&mut sys);
            cpu.reg.s[5] = 0x4048_F5C3; // 3.14f32 bits
            cpu.reg.s[31] = 0x8000_0000; // -0.0
            cpu.reg.fpscr = (1 << 30) | (1 << 27); // FPSCR.Z | FPSCR.V
        }
        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "fpu");
        let cpu = snaps[0].cpu0().expect("core0 is ARM");
        assert_eq!(cpu.s[5], 0x4048_F5C3);
        assert_eq!(cpu.s[31], 0x8000_0000);
        assert_eq!(cpu.fpscr, (1 << 30) | (1 << 27));
    }

    #[test]
    fn cpu_snapshot_sp_thread_msp_when_spsel_clear() {
        let mut reg = {
            let mut reg = Registers::default();
            reg.set_sp_main(0x2008_0000);
            reg.set_sp_process(0x2007_0000);
            reg.set_control(0);
            reg.set_mode(ExecMode::Thread);
            reg
        };
        assert_eq!(CpuSnapshot::from(&reg).sp(), 0x2008_0000);
        reg.set_control(0x02); // SPSEL=1 → PSP in Thread
        assert_eq!(CpuSnapshot::from(&reg).sp(), 0x2007_0000);
    }

    #[test]
    fn cpu_snapshot_sp_handler_ignores_spsel() {
        let reg = {
            let mut reg = Registers::default();
            reg.set_sp_main(0x2008_0000);
            reg.set_sp_process(0x2007_0000);
            reg.set_control(0x02); // SPSEL would pick PSP, but Handler forces MSP
            reg.set_mode(ExecMode::Handler);
            reg
        };
        assert_eq!(CpuSnapshot::from(&reg).sp(), 0x2008_0000);
    }

    #[test]
    fn xpsr_encodes_t_bit_and_flags() {
        let reg = {
            let mut reg = Registers::default();
            reg.apsr = Apsr {
                n: true,
                z: false,
                c: false,
                v: true,
                q: true,
                ge: 0b0101,
                ..Default::default()
            };
            reg.it_state = 0b1011_0111;
            reg
        };
        let snap = CpuSnapshot::from(&reg);
        assert_ne!(snap.xpsr & (1 << 24), 0, "T bit must be set in Thumb mode");
        assert_ne!(snap.xpsr & (1 << 31), 0, "N");
        assert_eq!(snap.xpsr & (1 << 30), 0, "Z");
        assert_ne!(snap.xpsr & (1 << 28), 0, "V");
        assert_ne!(snap.xpsr & (1 << 27), 0, "Q");
        assert_eq!((snap.xpsr >> 16) & 0xF, 0b0101, "GE");
        // ITSTATE[1:0] → bits [26:25]; [7:2] → bits [15:10]
        assert_eq!((snap.xpsr >> 25) & 0x03, 0b11);
        assert_eq!((snap.xpsr >> 10) & 0x3F, 0b101101);
    }

    #[test]
    fn control_bit_helpers() {
        let snap = CpuSnapshot {
            r: [0; 13],
            sp_main: 0,
            sp_process: 0,
            lr: 0,
            pc: 0,
            apsr: Apsr::default(),
            xpsr: 0,
            it_state: 0,
            primask: false,
            basepri: 0,
            faultmask: false,
            control: 0b0111, // nPRIV | SPSEL | FPCA
            mode: ExecMode::Thread,
            s: [0; 32],
            fpscr: 0,
        };
        assert!(snap.npriv());
        assert!(snap.spsel());
        assert!(snap.fpca());
    }

    #[test]
    fn exception_number_reads_ipsr_field() {
        let mut snap = CpuSnapshot::from(&Registers::default());
        // No IPSR yet on RP2350 — the bottom 9 bits of xPSR are 0.
        assert_eq!(snap.exception_number(), 0);
        // Confirm the helper masks correctly when set manually.
        snap.xpsr |= 0x000F;
        assert_eq!(snap.exception_number(), 0xF);
    }

    // ---- SnapshotRecorder behaviour ----

    #[test]
    fn capture_records_cpu_state_for_core0() {
        let mut sys = Rp2350System::new();
        {
            let cpu = arm_cpu(&mut sys);
            cpu.reg.r[0] = 42;
            cpu.reg.set_pc(0x2000_0100);
            cpu.reg.set_sp_main(0x2008_0000);
        }

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "initial");

        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].label, "initial");
        let cpu = snaps[0].cpu0().expect("core0 is ARM");
        assert_eq!(cpu.r[0], 42);
        assert_eq!(cpu.pc, 0x2000_0100);
        assert_eq!(cpu.sp_main, 0x2008_0000);
    }

    #[test]
    fn capture_records_wfe_sev_flags() {
        let mut sys = Rp2350System::new();
        {
            let cpu = arm_cpu(&mut sys);
            cpu.wfe_requested = true;
            cpu.sev_requested = true;
        }
        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "wfe");
        match &snaps[0].core0 {
            CoreSnapshot::Arm {
                wfe_requested,
                sev_requested,
                ..
            } => {
                assert!(*wfe_requested);
                assert!(*sev_requested);
            }
            CoreSnapshot::RiscV(_) => panic!("expected ARM core"),
        }
    }

    #[test]
    fn capture_records_both_dcp_instances() {
        let mut sys = Rp2350System::new();
        {
            let cpu = arm_cpu(&mut sys);
            cpu.coproc.dcp[0].xm = 0x1234;
            cpu.coproc.dcp[1].status = crate::cpu::dcp::STATUS_ENGAGED;
        }
        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "dcp");
        match &snaps[0].core0 {
            CoreSnapshot::Arm { dcp, .. } => {
                assert_eq!(dcp[0].xm, 0x1234);
                assert!(!dcp[0].engaged());
                assert!(dcp[1].engaged());
            }
            CoreSnapshot::RiscV(_) => panic!("expected ARM core"),
        }
    }

    #[test]
    fn capture_records_global_monitor_and_spinlocks() {
        let mut sys = Rp2350System::new();
        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "idle");
        sys.global_monitor.exclusive_read(1, 0x2000_0104, 2);
        sys.periph.sio.read(0, crate::sio::SPINLOCK0 + 4 * 30);
        snaps.capture(&sys, "held");
        let (idle, held) = (&snaps.all()[0], &snaps.all()[1]);
        assert_eq!(idle.global_monitor.reservation(1), None);
        assert_eq!(idle.spinlocks, 0);
        assert_eq!(
            held.global_monitor.reservation(1),
            Some(crate::exclusive::Reservation {
                granule: 0x2000_0100,
                size: 2
            })
        );
        assert_eq!(held.spinlocks, 1 << 30);
    }

    #[test]
    fn capture_records_the_local_exclusive_monitor() {
        let mut sys = Rp2350System::new();
        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "open");
        let tag = crate::cpu::state::ExclusiveTag {
            addr: 0x2000_1000,
            size: 4,
        };
        arm_cpu(&mut sys).local_monitor = Some(tag);
        snaps.capture(&sys, "exclusive");
        assert_ne!(snaps[0].core0, snaps[1].core0, "reservation is visible");
        match &snaps[1].core0 {
            CoreSnapshot::Arm { local_monitor, .. } => {
                assert_eq!(*local_monitor, Some(tag))
            }
            CoreSnapshot::RiscV(_) => panic!("expected ARM core"),
        }
    }

    #[test]
    fn capture_records_rcp_state_without_the_salt() {
        let mut sys = Rp2350System::new();
        let mut rec = SnapshotRecorder::new();
        rec.capture(&sys, "reset");
        assert_eq!(rec[0].rcp, [RcpSnapshot::default(); 2]);
        sys.rcp.cores[1] = crate::cpu::rcp::RcpCoreState {
            salt: 0x1234_5678_9abc_def0,
            salt_valid: true,
            count: 7,
            prng: 0x12_3456,
        };
        rec.capture(&sys, "salted");
        assert_eq!(
            rec[1].rcp[1],
            RcpSnapshot {
                salt_valid: true,
                count: 7,
                prng: 0x12_3456
            }
        );
        assert_eq!(rec[1].rcp[0], RcpSnapshot::default());
        let salt_dec = 0x1234_5678_9abc_def0u64.to_string();
        assert!(!format!("{:?}", rec[1]).contains(&salt_dec));
    }

    #[test]
    fn capture_records_each_cores_systick_at_the_capture_tick() {
        use crate::systick::{SYST_CSR, SYST_RVR, csr};
        let mut sys = Rp2350System::new();
        sys.scs0.systick_write(SYST_RVR, 99, 0);
        sys.scs0
            .systick_write(SYST_CSR, csr::ENABLE | csr::CLKSOURCE, 0);
        sys.scs1.systick_write(SYST_RVR, 5, 0);
        // 250 processor clocks later, without any lazy advance in between:
        // reload at edge 1, 1 -> 0 at edges 100 and 200, value 50 now.
        sys.current_tick = Tick(250);
        let mut rec = SnapshotRecorder::new();
        rec.capture(&sys, "t250");
        assert_eq!(
            rec[0].systick[0],
            SysTickSnapshot {
                csr: csr::ENABLE | csr::CLKSOURCE | csr::COUNTFLAG,
                rvr: 99,
                cvr: 50,
                pendst: false,
            }
        );
        assert_eq!(
            rec[0].systick[1],
            SysTickSnapshot {
                rvr: 5,
                ..SysTickSnapshot::default()
            }
        );
        // Capturing is side-effect free: the live counter was not advanced
        // and COUNTFLAG was not consumed.
        assert_eq!(sys.scs0.systick.peek(SYST_CSR) & csr::COUNTFLAG, 0);
        rec.capture(&sys, "again");
        assert_eq!(rec[1].systick, rec[0].systick);
        assert!(
            rec.dump()
                .contains("SysTick0: CSR=0x00010005 RVR=99 CVR=50")
        );
    }

    #[test]
    fn capture_reports_a_tickint_pend_the_live_state_has_not_latched_yet() {
        use crate::systick::{SYST_CSR, SYST_RVR, csr};
        let mut sys = Rp2350System::new();
        sys.scs0.systick_write(SYST_RVR, 99, 0);
        sys.scs0
            .systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 0);
        sys.current_tick = Tick(150);
        assert!(!sys.scs0.pendst_set(), "no lazy advance yet");
        let mut rec = SnapshotRecorder::new();
        rec.capture(&sys, "t150");
        assert!(rec[0].systick[0].pendst, "1 -> 0 at edge 100 with TICKINT");
        assert!(!sys.scs0.pendst_set(), "capture did not latch it");
        // Before the first 1 -> 0 there is nothing to report.
        sys.current_tick = Tick(50);
        rec.capture(&sys, "t50");
        assert!(!rec[1].systick[0].pendst);
    }

    /// Both cores run a `wfi` loop with their own SysTick: snapshots taken
    /// along the way (some while a core is WFI-asleep between SysTick
    /// wakes) are identical across two runs of the same system.
    #[test]
    fn systick_and_wfi_sleep_captures_are_deterministic_across_runs() {
        use crate::systick::{SYST_CSR, SYST_RVR, csr};
        const VTOR: u32 = 0x2000_2000;
        const HANDLER: u32 = 0x2000_3000;
        const C1: u32 = 0x2000_0100;
        fn run() -> Vec<String> {
            let mut sys = Rp2350System::new();
            // wfi ; adds r0, #1 ; b <wfi>
            sys.bus
                .sram_mut()
                .load(0x2000_0000, &[0x30, 0xBF, 0x01, 0x30, 0xFC, 0xE7]);
            sys.bus
                .sram_mut()
                .load(C1, &[0x30, 0xBF, 0x01, 0x30, 0xFC, 0xE7]);
            sys.bus.sram_mut().load(HANDLER, &[0x70, 0x47]); // bx lr
            sys.bus
                .sram_mut()
                .load(VTOR + 4 * 15, &(HANDLER | 1).to_le_bytes());
            sys.scs0.write(0xD08, VTOR);
            let cpu = arm_cpu(&mut sys);
            cpu.reg.set_pc(0x2000_0000);
            cpu.reg.set_sp_main(0x2004_0000);
            sys.launch_core1(C1 | 1, 0x2007_0000, VTOR);
            let on = csr::ENABLE | csr::TICKINT | csr::CLKSOURCE;
            sys.scs0.systick_write(SYST_RVR, 49, 0);
            sys.scs0.systick_write(SYST_CSR, on, 0);
            sys.scs1.systick_write(SYST_RVR, 70, 0);
            sys.scs1.systick_write(SYST_CSR, on, 0);
            let mut rec = SnapshotRecorder::new();
            for i in 0..400 {
                assert!(sys.step_one(), "{:?}", sys.halt_reason());
                if i % 37 == 0 {
                    rec.capture(&sys, &format!("s{i}"));
                }
            }
            assert!(rec.snapshots.iter().any(|s| s.wfi_sleeping == [true, true]));
            assert!(
                rec.snapshots
                    .iter()
                    .any(|s| s.systick[0].cvr != s.systick[1].cvr)
            );
            assert!(rec.dump().contains("core0 sleeping: wfe=false wfi=true"));
            rec.snapshots.iter().map(|s| format!("{s:?}")).collect()
        }
        let a = run();
        assert_eq!(a, run());
        assert_ne!(a[1], a[2], "SysTick state moves between captures");
    }

    #[test]
    fn capture_records_riscv_core() {
        let sys = Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::RiscV,
        });
        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "rv");
        assert!(matches!(snaps[0].core0, CoreSnapshot::RiscV(_)));
        assert!(matches!(snaps[0].core1, CoreSnapshot::RiscV(_)));
        assert!(snaps[0].cpu0().is_none());
    }

    #[test]
    fn capture_records_gpio_state() {
        let mut sys = Rp2350System::new();
        sys.resolved_gpio.set_out(1 << 25);
        sys.resolved_gpio.set_oe(1 << 25);
        sys.resolved_gpio.set_input(0b1100);

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "gpio");
        assert!(snaps[0].gpio.pin_out(25));
        assert!(snaps[0].gpio.pin_oe(25));
        assert!(snaps[0].gpio.pin_in(2));
    }

    #[test]
    fn capture_with_probes_reads_sram() {
        let mut sys = Rp2350System::new();
        sys.bus.sram_mut().load(0x2000_0100, &42u32.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_0200, &0xDEAD_BEEFu32.to_le_bytes());

        let mut snaps = SnapshotRecorder::new();
        snaps.capture_with_probes(&sys, "probed", &[0x2000_0100, 0x2000_0200]);

        assert_eq!(snaps[0].probes.len(), 2);
        assert_eq!(snaps[0].probes[0], (0x2000_0100, Some(42)));
        assert_eq!(snaps[0].probes[1], (0x2000_0200, Some(0xDEAD_BEEF)));
    }

    #[test]
    fn probe_unreadable_address_records_none() {
        let sys = Rp2350System::new();
        let mut snaps = SnapshotRecorder::new();
        // 0x40000000+ is APB peripheral space, not readable via memory regions.
        snaps.capture_with_probes(&sys, "bad", &[0x4000_0000, 0x2000_0000]);
        assert_eq!(snaps[0].probes.len(), 2);
        assert_eq!(snaps[0].probes[0], (0x4000_0000, None));
        assert_eq!(snaps[0].probes[1], (0x2000_0000, Some(0)));
    }

    #[test]
    fn find_first_last_and_all() {
        let mut sys = Rp2350System::new();
        let mut snaps = SnapshotRecorder::new();
        arm_cpu(&mut sys).reg.r[0] = 1;
        snaps.capture(&sys, "step");
        arm_cpu(&mut sys).reg.r[0] = 2;
        snaps.capture(&sys, "step");
        arm_cpu(&mut sys).reg.r[0] = 3;
        snaps.capture(&sys, "step");

        assert_eq!(snaps.find_first("step").unwrap().cpu0().unwrap().r[0], 1);
        assert_eq!(snaps.find_last("step").unwrap().cpu0().unwrap().r[0], 3);
        assert_eq!(snaps.find_all("step").len(), 3);
        assert!(snaps.find_first("missing").is_none());
    }

    #[test]
    fn index_by_label() {
        let mut sys = Rp2350System::new();
        arm_cpu(&mut sys).reg.r[0] = 99;
        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "test");
        assert_eq!(snaps["test"].cpu0().unwrap().r[0], 99);
    }

    #[test]
    #[should_panic(expected = "no snapshot with label")]
    fn index_by_missing_label_panics() {
        let snaps = SnapshotRecorder::new();
        let _ = &snaps["missing"];
    }

    #[test]
    fn dump_includes_core_and_gpio_lines() {
        let mut sys = Rp2350System::new();
        {
            let cpu = arm_cpu(&mut sys);
            cpu.reg.set_pc(0x2000_0000);
            cpu.reg.r[0] = 0x42;
        }
        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "init");

        let out = snaps.dump();
        assert!(out.contains("\"init\""));
        assert!(out.contains("core0:"));
        assert!(out.contains("PC=0x20000000"));
        assert!(out.contains("xPSR="));
        assert!(out.contains("CONTROL="));
        assert!(out.contains("GPIO:"));
    }

    #[test]
    fn dump_shows_riscv_registers() {
        let sys = Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::Arm,
        });
        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "rv");
        let out = snaps.dump();
        assert!(out.contains("core0: RISC-V"));
        assert!(out.contains(" a0="));
        assert!(out.contains("core1: PC="));
    }

    #[test]
    fn dump_shows_unreadable_probe() {
        let sys = Rp2350System::new();
        let mut snaps = SnapshotRecorder::new();
        snaps.capture_with_probes(&sys, "p", &[0x4000_0000]);
        let out = snaps.dump();
        assert!(out.contains("<unreadable>"));
    }

    // ---- DMA snapshot ----

    #[test]
    fn snapshot_captures_variant_errata_and_pending_dma_state() {
        use mimop_rp_common::errata::{Package, Rp2350Stepping, Stepping};
        use mimop_rp_common::write_kind::WriteKind;

        let variant =
            crate::errata::ChipVariant::new(Stepping::Rp2350(Rp2350Stepping::A2), Package::Qfn60)
                .unwrap();
        let mut sys = Rp2350System::with_errata(
            crate::errata::ErrataConfig::new(variant)
                .with_override("RP2350-E8", crate::errata::Override::ForceOff),
        )
        .unwrap();
        sys.dma.write_reg(8, 0, WriteKind::Normal);
        sys.dma.write_reg(12, 1 | (0x3f << 17), WriteKind::Normal);
        let mut recorder = SnapshotRecorder::new();
        recorder.capture(&sys, "pending");
        assert_eq!(recorder[0].variant, variant);
        assert_eq!(recorder[0].errata, *sys.errata());
        assert!(!recorder[0].errata.has(crate::errata::RP2350_E8));
        assert_eq!(recorder[0].dma.settle.zero_new, 1);
        assert_eq!(recorder[0].dma.last_writer, None);
    }

    #[test]
    fn dma_snapshot_defaults_to_zero() {
        let sys = Rp2350System::new();
        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "idle");

        let dma = &snaps[0].dma;
        // All 16 channels visible (RP2350 channel count).
        assert_eq!(dma.channels.len(), 16);
        for (idx, ch) in dma.channels.iter().enumerate() {
            assert_eq!(*ch, DmaChannelSnapshot::default(), "ch{idx} at reset");
        }
        assert_eq!(dma.intr, 0);
        assert_eq!(dma.ints, [0, 0, 0, 0]);
    }

    #[test]
    fn dma_snapshot_captures_channel_addr_writes() {
        use mimop_rp_common::write_kind::WriteKind;

        let mut sys = Rp2350System::new();
        // Channel 0: program READ_ADDR/WRITE_ADDR/TRANS_COUNT via the
        // controller's MMIO interface directly. This stays decoupled from
        // SystemBus routing — the snapshot accessor itself is the unit
        // under test, not the bus wiring (already covered elsewhere).
        let ch0_read_addr = 0x00;
        let ch0_write_addr = 0x04;
        let ch0_trans_count = 0x08;
        sys.dma
            .write_reg(ch0_read_addr, 0x2000_0100, WriteKind::Normal);
        sys.dma
            .write_reg(ch0_write_addr, 0x2000_0200, WriteKind::Normal);
        sys.dma.write_reg(ch0_trans_count, 42, WriteKind::Normal);
        // Channel 12 (RP2350-only) gets a distinct WRITE_ADDR so a stride
        // bug would surface in the snapshot.
        sys.dma
            .write_reg(12 * 0x40 + ch0_write_addr, 0xDEAD_BEEF, WriteKind::Normal);

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "programmed");

        let ch0 = snaps[0].dma.channels[0];
        assert_eq!(ch0.read_addr, 0x2000_0100);
        assert_eq!(ch0.write_addr, 0x2000_0200);
        assert_eq!(ch0.trans_count, 42, "reload value visible while idle");
        assert!(!ch0.busy);
        assert!(!ch0.en);
        assert_eq!(ch0.remaining, 0);

        let ch12 = snaps[0].dma.channels[12];
        assert_eq!(
            ch12.write_addr, 0xDEAD_BEEF,
            "RP2350-only channel 12 reachable via snapshot"
        );
    }

    #[test]
    fn dma_snapshot_captures_busy_after_trigger() {
        use mimop_rp_common::write_kind::WriteKind;

        let mut sys = Rp2350System::new();
        // Program ch0 then trigger via CTRL_TRIG. TREQ_SEL=0x3F (unpaced),
        // EN=1, no increments, no IRQ_QUIET — single byte transfer.
        let ctrl_trig = 0x0C;
        sys.dma.write_reg(0x00, 0x2000_0100, WriteKind::Normal);
        sys.dma.write_reg(0x04, 0x2000_0200, WriteKind::Normal);
        sys.dma.write_reg(0x08, 4, WriteKind::Normal);
        let ctrl = 1 | (0x3F << 17); // EN | TREQ_UNPACED
        sys.dma.write_reg(ctrl_trig, ctrl, WriteKind::Normal);

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "running");

        let ch0 = snaps[0].dma.channels[0];
        assert!(ch0.busy, "BUSY visible after CTRL_TRIG");
        assert!(ch0.en);
        assert_eq!(ch0.remaining, 4, "live remaining counter");
        assert_eq!(
            ch0.trans_count, 4,
            "trans_count snapshots remaining while busy"
        );
        assert_ne!(ch0.ctrl & 1, 0, "EN bit reflected in raw ctrl");
    }

    #[test]
    fn dma_snapshot_captures_intr_and_ints() {
        use mimop_rp_common::write_kind::WriteKind;

        let mut sys = Rp2350System::new();
        // Single-step a channel to completion so INTR sets bit 0.
        sys.dma.write_reg(0x00, 0x2000_0100, WriteKind::Normal);
        sys.dma.write_reg(0x04, 0x2000_0200, WriteKind::Normal);
        sys.dma.write_reg(0x08, 1, WriteKind::Normal);
        sys.dma.write_reg(0x0C, 1 | (0x3F << 17), WriteKind::Normal);
        let _ = sys.dma.step(0);

        // Enable IRQ0 on ch0, IRQ3 on ch12.
        sys.dma.write_reg(0x404, 0x0001, WriteKind::Normal); // INTE0
        sys.dma.write_reg(0x434, 0x1000, WriteKind::Normal); // INTE3
        sys.dma.write_reg(0x438, 0x1000, WriteKind::Normal); // INTF3 force ch12

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "irq");

        let dma = &snaps[0].dma;
        assert_eq!(dma.intr & 1, 1, "ch0 completion bit visible in INTR");
        assert_eq!(dma.ints[0], 0x0001, "INTS0 = INTR & INTE0 (ch0)");
        assert_eq!(
            dma.ints[3], 0x1000,
            "INTS3 = (INTR | INTF3) & INTE3 (ch12 forced)"
        );
        // ch0 finished → no longer busy.
        assert!(!dma.channels[0].busy);
    }

    // ---- PIO snapshot ----

    #[test]
    fn pio_snapshot_defaults_to_zero() {
        let sys = Rp2350System::new();
        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "idle");

        let pio = &snaps[0].pio;
        for (block_idx, block) in pio.blocks.iter().enumerate() {
            assert_eq!(block.ctrl, 0, "PIO{block_idx} CTRL at reset");
            // INTR reset value: TXNFULL bits[7:4] are 1 for all four empty
            // TX FIFOs (0xF0). SM IRQ bits and RXNEMPTY bits are 0.
            assert_eq!(block.intr, 0xF0, "PIO{block_idx} INTR reset");
            // INTE0 / INTE1 are zero at reset → masked status is 0.
            assert_eq!(block.ints0, 0);
            assert_eq!(block.ints1, 0);
            assert_eq!(block.gpio_out, 0);
            assert_eq!(block.gpio_oe, 0);
            for (sm_idx, sm) in block.sms.iter().enumerate() {
                assert!(!sm.enabled, "PIO{block_idx} SM{sm_idx} disabled at reset");
                assert_eq!(sm.pc, 0);
                assert_eq!(sm.tx_level, 0);
                assert_eq!(sm.rx_level, 0);
                // RP2350 PIO reset CLKDIV is 1.0 (int=1, frac=0):
                // raw register = 1<<16.
                assert_eq!(sm.clkdiv, 1 << 16);
            }
        }
    }

    #[test]
    fn pio_snapshot_captures_sm_enable_and_pc() {
        use mimop_core::time::Tick;
        use mimop_rp_common::write_kind::WriteKind;

        let mut sys = Rp2350System::new();
        // Move SM0's PC to a known value via wrap_bottom (forces PC=4 on
        // restart). Simpler: write directly into the SmState via the pub
        // field, which is the public surface we already rely on elsewhere.
        sys.periph.pio0.sm[0].pc = 7;
        sys.periph.pio0.sm[2].pc = 19;
        // Enable PIO0 SM0 + SM2 via CTRL.
        sys.periph.pio0.set_ctrl(0b0101, Tick(0));
        // Push a couple of TX entries on SM1 so tx_level shows non-zero.
        sys.periph.pio0.fifo[1].tx_push(0xAA);
        sys.periph.pio0.fifo[1].tx_push(0xBB);
        // Touch PIO1 / PIO2 too so all three blocks are exercised.
        sys.periph.pio1.set_ctrl(0b0010, Tick(0));
        sys.periph
            .pio2
            .write_reg(0x000, 0b1000, WriteKind::Normal, Tick(0));

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "live");

        let blk0 = &snaps[0].pio.blocks[0];
        assert!(blk0.sms[0].enabled);
        assert!(!blk0.sms[1].enabled);
        assert!(blk0.sms[2].enabled);
        assert_eq!(blk0.sms[0].pc, 7);
        assert_eq!(blk0.sms[2].pc, 19);
        assert_eq!(blk0.sms[1].tx_level, 2, "SM1 TX FIFO holds two words");
        assert_eq!(blk0.ctrl & 0xF, 0b0101);

        // PIO1 SM1 enabled.
        assert!(snaps[0].pio.blocks[1].sms[1].enabled);
        // PIO2 SM3 enabled via write_reg path.
        assert!(snaps[0].pio.blocks[2].sms[3].enabled);
    }

    #[test]
    fn pio_snapshot_clkdiv_round_trip() {
        use mimop_core::time::Tick;
        use mimop_rp_common::write_kind::WriteKind;

        let mut sys = Rp2350System::new();
        // SM0_CLKDIV at offset 0xC8: int=125, frac=0x40.
        let clkdiv = (125u32 << 16) | (0x40 << 8);
        sys.periph
            .pio0
            .write_reg(0x0C8, clkdiv, WriteKind::Normal, Tick(0));

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "clkdiv");

        let sm0 = snaps[0].pio.blocks[0].sms[0];
        assert_eq!(sm0.clkdiv, clkdiv);
    }

    // ---- Time-series & equality ----

    // ---- UI-3: JSON exporters ----

    #[test]
    fn dma_snapshot_json_serialises_default_shape() {
        let sys = Rp2350System::new();
        let json = dma_snapshot_json(&sys);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(v["channels"].as_array().unwrap().len(), 16);
        assert_eq!(v["ints"].as_array().unwrap().len(), 4);
        assert_eq!(v["intr"].as_u64(), Some(0));
        // Every per-channel field with its expected JSON type.
        let ch0 = &v["channels"][0];
        assert_eq!(ch0["read_addr"].as_u64(), Some(0));
        assert_eq!(ch0["busy"].as_bool(), Some(false));
        assert_eq!(ch0["en"].as_bool(), Some(false));
        assert_eq!(ch0["remaining"].as_u64(), Some(0));
    }

    #[test]
    fn dma_snapshot_json_round_trips_ch0_after_write() {
        use mimop_rp_common::write_kind::WriteKind;
        let mut sys = Rp2350System::new();
        sys.dma.write_reg(0x00, 0xDEAD_BEEF, WriteKind::Normal); // ch0 READ_ADDR
        sys.dma.write_reg(0x04, 0x2000_0200, WriteKind::Normal); // ch0 WRITE_ADDR
        sys.dma.write_reg(0x08, 42, WriteKind::Normal); // ch0 TRANS_COUNT

        let json = dma_snapshot_json(&sys);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["channels"][0]["read_addr"].as_u64(), Some(0xDEAD_BEEF));
        assert_eq!(v["channels"][0]["write_addr"].as_u64(), Some(0x2000_0200));
        assert_eq!(v["channels"][0]["trans_count"].as_u64(), Some(42));
    }

    #[test]
    fn pio_snapshot_json_serialises_default_shape() {
        let sys = Rp2350System::new();
        let json = pio_snapshot_json(&sys);
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        let blocks = v["blocks"].as_array().expect("blocks array");
        assert_eq!(blocks.len(), 3);
        for blk in blocks {
            // INTR reset value is 0xF0 (TXNFULL bits[7:4] set per UI-2 test).
            assert_eq!(blk["intr"].as_u64(), Some(0xF0));
            assert_eq!(blk["sms"].as_array().unwrap().len(), 4);
            // Default CLKDIV = 1<<16 (int=1.0).
            assert_eq!(blk["sms"][0]["clkdiv"].as_u64(), Some(1 << 16));
            assert_eq!(blk["sms"][0]["enabled"].as_bool(), Some(false));
            assert_eq!(blk["sms"][0]["pc"].as_u64(), Some(0));
        }
    }

    #[test]
    fn pio_snapshot_json_reflects_pc_and_enable() {
        use mimop_core::time::Tick;
        let mut sys = Rp2350System::new();
        sys.periph.pio0.sm[1].pc = 7;
        sys.periph.pio0.set_ctrl(0b0010, Tick(0));

        let json = pio_snapshot_json(&sys);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["blocks"][0]["sms"][1]["pc"].as_u64(), Some(7));
        assert_eq!(v["blocks"][0]["sms"][1]["enabled"].as_bool(), Some(true));
    }

    /// Pin the exact JSON key set of dma_snapshot_json's public contract.
    ///
    /// The Web UI parses these keys; silently adding or removing one is a
    /// schema break that this test catches in CI. Keys appear here in the
    /// order serde_json's default `BTreeMap`-backed `Object` produces them
    /// (alphabetical), and that order is also fixed: if a transitive dep
    /// ever flips `serde_json/preserve_order` on, this test fails loudly so
    /// the change is intentional, not a silent contract drift.
    #[test]
    fn dma_snapshot_json_key_set_is_pinned() {
        let sys = Rp2350System::new();
        let json = dma_snapshot_json(&sys);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();

        let top: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(top, ["channels", "intr", "ints"]);

        let ch_keys: Vec<&str> = v["channels"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            ch_keys,
            [
                "busy",
                "ctrl",
                "en",
                "read_addr",
                "remaining",
                "trans_count",
                "write_addr",
            ]
        );

        // Also pin the bytewise prefix so dep-flip preserve_order would
        // surface here instead of a JS runtime parse failure.
        assert!(
            json.starts_with(
                r#"{"channels":[{"busy":false,"ctrl":0,"en":false,"read_addr":0,"remaining":0,"trans_count":0,"write_addr":0},"#
            ),
            "dma_snapshot_json prefix drifted: {json}"
        );
    }

    /// Pin the exact JSON key set of pio_snapshot_json's public contract
    /// at every nesting level (top / block / sm). See
    /// `dma_snapshot_json_key_set_is_pinned` for the rationale.
    #[test]
    fn pio_snapshot_json_key_set_is_pinned() {
        let sys = Rp2350System::new();
        let json = pio_snapshot_json(&sys);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();

        let top: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(top, ["blocks"]);

        let blk_keys: Vec<&str> = v["blocks"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        // BTreeMap alphabetical: "intr" < "ints0" < "ints1" (3-char prefix
        // wins over 4-char prefix, common confusion).
        assert_eq!(
            blk_keys,
            [
                "ctrl", "flevel", "fstat", "gpio_oe", "gpio_out", "gpiobase", "intr", "ints0",
                "ints1", "sms",
            ]
        );

        let sm_keys: Vec<&str> = v["blocks"][0]["sms"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            sm_keys,
            [
                "clkdiv",
                "enabled",
                "execctrl",
                "pc",
                "pinctrl",
                "rx_level",
                "shiftctrl",
                "tx_level",
            ]
        );
    }

    #[test]
    fn dma_pio_snapshots_advance_over_time() {
        use mimop_rp_common::write_kind::WriteKind;

        let mut sys = Rp2350System::new();
        // Program ch0 with 3 unpaced word transfers, then step DMA twice
        // between captures so `remaining` decreases monotonically.
        sys.dma.write_reg(0x00, 0x2000_0100, WriteKind::Normal);
        sys.dma.write_reg(0x04, 0x2000_0200, WriteKind::Normal);
        sys.dma.write_reg(0x08, 3, WriteKind::Normal);
        sys.dma.write_reg(0x0C, 1 | (0x3F << 17), WriteKind::Normal);

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "t0");

        let _ = sys.dma.step(0);
        snaps.capture(&sys, "t1");

        let _ = sys.dma.step(0);
        snaps.capture(&sys, "t2");

        let r0 = snaps[0].dma.channels[0].remaining;
        let r1 = snaps[1].dma.channels[0].remaining;
        let r2 = snaps[2].dma.channels[0].remaining;
        assert_eq!((r0, r1, r2), (3, 2, 1));

        // Snapshot equality: each tick's DMA differs because remaining
        // moved. PIO sub-snapshot stays identical (no PIO activity).
        assert_ne!(snaps[0].dma, snaps[1].dma);
        assert_eq!(snaps[0].pio, snaps[1].pio);
    }
}
