use mimop::time::Tick;

use crate::core::{RpScs, SleepKind};
use crate::cpu::state::{Apsr, CpuState, ExecMode};
use crate::sio::GpioState;
use crate::system::Rp2040System;

/// A point-in-time capture of system state for test debugging.
///
/// Lightweight: captures registers, GPIO, NVIC summary, and halt status.
/// Does NOT capture memory (too large). Use `probes` to capture specific
/// memory values at snapshot time.
/// Per-core NVIC state snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NvicSnapshot {
    pub enabled: u32,
    pub pending: u32,
    pub active: u32,
    pub active_exception_depth: usize,
}

/// Per-core state snapshot (CPU + NVIC + emulator state).
#[derive(Debug, Clone)]
pub struct CoreSnapshot {
    pub cpu: CpuSnapshot,
    pub nvic: NvicSnapshot,
    pub scs: RpScs,
    pub sleep_kind: Option<SleepKind>,
    pub running: bool,
    pub wfe_sleeping: bool,
    pub event_register: bool,
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub label: String,
    pub tick: Tick,
    pub dormant: mimop_rp_common::Dormant,
    pub sleep: bool,
    pub enabled: [u32; 2],
    /// Snapshot records identity and peripheral state, not the ROM/flash arrays.
    pub boot_rom_sha256: Option<String>,
    /// Flash protocol state, including write enable and modification generation.
    pub qspi: crate::qspi::Qspi,
    pub syscfg: crate::syscfg::Syscfg,
    pub xip_mapped: bool,
    /// Construction-time silicon and errata selection affect later behaviour.
    pub variant: mimop_rp_common::errata::ChipVariant,
    pub errata: mimop_rp_common::errata::ErrataSet,
    /// DMA state used by CHAIN_TO, CHAN_ABORT, and zero-count completion.
    pub dma: mimop_rp_common::dma::DmaSettleState,
    pub dma_last_writer: Option<u8>,
    pub cpu: CpuSnapshot,
    pub core0: CoreSnapshot,
    pub core1: CoreSnapshot,
    pub gpio: GpioState,
    pub halted: bool,
    pub halt_reason: Option<String>,
    /// Kept for backwards compatibility — same as core0.scs.nvic fields.
    pub nvic_enabled: u32,
    pub nvic_pending: u32,
    pub nvic_active: u32,
    /// Memory probes: (address, result) pairs captured at snapshot time.
    /// `None` means the address was not readable (e.g., outside SRAM).
    pub probes: Vec<(u32, Option<u32>)>,
}

/// CPU register snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpuSnapshot {
    pub r: [u32; 13],
    pub sp_main: u32,
    pub sp_process: u32,
    pub lr: u32,
    pub pc: u32,
    pub apsr: Apsr,
    pub primask: bool,
    pub control: u8,
    pub mode: ExecMode,
    pub ipsr: u8,
    pub epsr_t: bool,
}

impl CpuSnapshot {
    /// Returns the active stack pointer value.
    pub fn sp(&self) -> u32 {
        if self.mode == ExecMode::Handler || self.control & 0x02 == 0 {
            self.sp_main
        } else {
            self.sp_process
        }
    }
}

impl From<&CpuState> for CpuSnapshot {
    fn from(cpu: &CpuState) -> Self {
        Self {
            r: cpu.r,
            sp_main: cpu.sp_main,
            sp_process: cpu.sp_process,
            lr: cpu.lr,
            pc: cpu.pc,
            apsr: cpu.apsr,
            primask: cpu.primask,
            control: cpu.control,
            mode: cpu.mode,
            ipsr: cpu.ipsr,
            epsr_t: cpu.epsr_t,
        }
    }
}

/// Records snapshots during test execution.
///
/// Separate from `TraceRecorder` — trace records external I/O events,
/// snapshots record system state for debugging.
pub struct SnapshotRecorder {
    snapshots: Vec<Snapshot>,
}

impl Default for SnapshotRecorder {
    fn default() -> Self {
        Self::new()
    }
}

impl SnapshotRecorder {
    pub fn new() -> Self {
        Self {
            snapshots: Vec::new(),
        }
    }

    /// Capture a snapshot of the current system state.
    pub fn capture(&mut self, sys: &Rp2040System, label: &str) {
        self.capture_with_probes(sys, label, &[]);
    }

    /// Capture a snapshot with memory probes at specific SRAM addresses.
    /// Each address is read as a 32-bit word from SRAM.
    pub fn capture_with_probes(&mut self, sys: &Rp2040System, label: &str, probe_addrs: &[u32]) {
        let probes: Vec<(u32, Option<u32>)> = probe_addrs
            .iter()
            .map(|&addr| (addr, sys.bus.sram().read32(addr)))
            .collect();

        let mut scs0 = sys.core0.scs.clone();
        scs0.advance(sys.current_tick.0.saturating_sub(1));
        let mut scs1 = sys.core1.scs.clone();
        scs1.advance(sys.current_tick.0.saturating_sub(1));
        let core0 = CoreSnapshot {
            cpu: CpuSnapshot::from(&sys.core0.cpu),
            nvic: NvicSnapshot {
                enabled: sys.core0.scs.nvic.enabled(),
                pending: sys.core0.scs.nvic.pending(),
                active: sys.core0.scs.nvic.active(),
                active_exception_depth: sys.core0.active_exception_depth(),
            },
            scs: scs0,
            sleep_kind: sys.core0.sleep_kind(),
            running: sys.core0.is_running(),
            wfe_sleeping: sys.core0.is_wfe_sleeping(),
            event_register: sys.core0.event_register(),
        };
        let core1 = CoreSnapshot {
            cpu: CpuSnapshot::from(&sys.core1.cpu),
            nvic: NvicSnapshot {
                enabled: sys.core1.scs.nvic.enabled(),
                pending: sys.core1.scs.nvic.pending(),
                active: sys.core1.scs.nvic.active(),
                active_exception_depth: sys.core1.active_exception_depth(),
            },
            scs: scs1,
            sleep_kind: sys.core1.sleep_kind(),
            running: sys.core1.is_running(),
            wfe_sleeping: sys.core1.is_wfe_sleeping(),
            event_register: sys.core1.event_register(),
        };

        self.snapshots.push(Snapshot {
            label: label.to_string(),
            tick: sys.current_tick,
            dormant: sys.periph.xosc.power,
            sleep: sys.in_deep_sleep(),
            enabled: [sys.periph.clocks.read(0xb0), sys.periph.clocks.read(0xb4)],
            boot_rom_sha256: match sys.boot_mode() {
                crate::bootrom::BootMode::DirectElf => None,
                crate::bootrom::BootMode::RomFlash(rom) => Some(rom.sha256_hex().to_owned()),
            },
            qspi: sys.periph.qspi.clone(),
            syscfg: sys.periph.syscfg.clone(),
            xip_mapped: sys.bus.xip().size() != 0,
            variant: sys.variant(),
            errata: *sys.errata(),
            dma: sys.dma.settle_state(),
            dma_last_writer: sys.dma.last_writer(),
            cpu: core0.cpu.clone(),
            nvic_enabled: core0.nvic.enabled,
            nvic_pending: core0.nvic.pending,
            nvic_active: core0.nvic.active,
            core0,
            core1,
            gpio: sys.resolved_gpio.clone(),
            halted: sys.is_halted(),
            halt_reason: sys.halt_reason().map(|s| s.to_string()),
            probes,
        });
    }

    pub fn len(&self) -> usize {
        self.snapshots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }

    /// Get all snapshots.
    pub fn all(&self) -> &[Snapshot] {
        &self.snapshots
    }

    /// Find the first snapshot with the given label.
    pub fn find_first(&self, label: &str) -> Option<&Snapshot> {
        self.snapshots.iter().find(|s| s.label == label)
    }

    /// Find the last snapshot with the given label.
    pub fn find_last(&self, label: &str) -> Option<&Snapshot> {
        self.snapshots.iter().rev().find(|s| s.label == label)
    }

    /// Find all snapshots with the given label.
    pub fn find_all(&self, label: &str) -> Vec<&Snapshot> {
        self.snapshots.iter().filter(|s| s.label == label).collect()
    }

    /// Format all snapshots for debug output.
    pub fn dump(&self) -> String {
        let mut out = String::new();
        for (i, snap) in self.snapshots.iter().enumerate() {
            out.push_str(&format!(
                "[{}] \"{}\" tick={} PC={:#010x} halted={}\n",
                i, snap.label, snap.tick.0, snap.cpu.pc, snap.halted
            ));
            out.push_str(&format!(
                "  R0-R3: [{:#010x}, {:#010x}, {:#010x}, {:#010x}]\n",
                snap.cpu.r[0], snap.cpu.r[1], snap.cpu.r[2], snap.cpu.r[3]
            ));
            out.push_str(&format!(
                "  SP={:#010x} LR={:#010x} mode={:?}\n",
                snap.cpu.sp(),
                snap.cpu.lr,
                snap.cpu.mode
            ));
            out.push_str(&format!(
                "  GPIO: out={:#010x} oe={:#010x} in={:#010x}\n",
                snap.gpio.out(),
                snap.gpio.oe(),
                snap.gpio.input()
            ));
            if snap.nvic_enabled != 0 || snap.nvic_pending != 0 || snap.nvic_active != 0 {
                out.push_str(&format!(
                    "  NVIC0: enabled={:#010x} pending={:#010x} active={:#010x}\n",
                    snap.nvic_enabled, snap.nvic_pending, snap.nvic_active
                ));
            }
            if snap.core0.sleep_kind.is_some() || snap.core0.event_register {
                out.push_str(&format!(
                    "  Core0: sleep_kind={:?} event_register={}\n",
                    snap.core0.sleep_kind, snap.core0.event_register
                ));
            }
            if snap.core1.running {
                out.push_str(&format!(
                    "  Core1: PC={:#010x} running={} sleep_kind={:?} event_register={}\n",
                    snap.core1.cpu.pc,
                    snap.core1.running,
                    snap.core1.sleep_kind,
                    snap.core1.event_register
                ));
                let n1 = &snap.core1.nvic;
                if n1.enabled != 0 || n1.pending != 0 || n1.active != 0 {
                    out.push_str(&format!(
                        "  NVIC1: enabled={:#010x} pending={:#010x} active={:#010x}\n",
                        n1.enabled, n1.pending, n1.active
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
    use crate::cpu::state::Registers;

    #[test]
    fn capture_records_cpu_state() {
        let mut sys = Rp2040System::new();
        sys.core0.cpu.r[0] = 42;
        sys.core0.cpu.pc = 0x20000100;
        sys.core0.cpu.sp_main = 0x20042000;

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "initial");

        assert_eq!(snaps.len(), 1);
        assert_eq!(snaps[0].label, "initial");
        assert_eq!(snaps[0].cpu.r[0], 42);
        assert_eq!(snaps[0].cpu.pc, 0x20000100);
        assert_eq!(snaps[0].cpu.sp_main, 0x20042000);
    }

    #[test]
    fn capture_keeps_syscfg_state_separate_from_live_peripheral() {
        let mut sys = Rp2040System::new();
        sys.periph
            .syscfg
            .write(0x4000_4000, 0x1234, crate::bus::WriteKind::Normal);
        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "syscfg");
        sys.periph.syscfg.reset();

        assert_eq!(snaps[0].syscfg.read(0x4000_4000), 0x1234);
        assert_eq!(sys.periph.syscfg.read(0x4000_4000), 0);
    }

    #[test]
    fn capture_records_gpio_state() {
        let mut sys = Rp2040System::new();
        sys.write_sio(0x010, 1 << 25);
        sys.write_sio(0x020, (1 << 25) | (1 << 16));
        sys.set_gpio_input(0b1100);
        // Snapshot captures resolved_gpio (physical pin state).
        // Sync manually here (normally done by step_one's resolve_gpio).
        sys.resolved_gpio.set_out(1 << 25);
        sys.resolved_gpio.set_oe((1 << 25) | (1 << 16));
        sys.resolved_gpio.set_input(0b1100);

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "gpio");

        assert!(snaps[0].gpio.pin_out(25));
        assert!(snaps[0].gpio.pin_oe(16));
        assert!(snaps[0].gpio.pin_in(2));
    }

    #[test]
    fn capture_records_halted_state() {
        let mut sys = Rp2040System::new();
        // Load an undefined instruction to halt
        sys.bus.sram_mut().load(0x20000000, &[0xAD, 0xDE]);
        sys.core0.cpu.pc = 0x20000000;
        sys.core0.cpu.sp_main = 0x20042000;
        sys.step_one();

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "halted");

        assert!(snaps[0].halted);
        assert!(snaps[0].halt_reason.is_some());
    }

    #[test]
    fn capture_with_probes_reads_sram() {
        let mut sys = Rp2040System::new();
        sys.bus.sram_mut().load(0x20000100, &42u32.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x20000200, &0xDEADBEEFu32.to_le_bytes());

        let mut snaps = SnapshotRecorder::new();
        snaps.capture_with_probes(&sys, "probed", &[0x20000100, 0x20000200]);

        assert_eq!(snaps[0].probes.len(), 2);
        assert_eq!(snaps[0].probes[0], (0x20000100, Some(42)));
        assert_eq!(snaps[0].probes[1], (0x20000200, Some(0xDEADBEEF)));
    }

    #[test]
    fn find_first_and_last() {
        let mut sys = Rp2040System::new();
        let mut snaps = SnapshotRecorder::new();

        sys.core0.cpu.r[0] = 1;
        snaps.capture(&sys, "step");
        sys.core0.cpu.r[0] = 2;
        snaps.capture(&sys, "step");
        sys.core0.cpu.r[0] = 3;
        snaps.capture(&sys, "step");

        assert_eq!(snaps.find_first("step").unwrap().cpu.r[0], 1);
        assert_eq!(snaps.find_last("step").unwrap().cpu.r[0], 3);
        assert_eq!(snaps.find_all("step").len(), 3);
        assert!(snaps.find_first("missing").is_none());
    }

    #[test]
    fn index_by_label() {
        let mut sys = Rp2040System::new();
        sys.core0.cpu.r[0] = 99;

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "test");

        assert_eq!(snaps["test"].cpu.r[0], 99);
    }

    #[test]
    #[should_panic(expected = "no snapshot with label")]
    fn index_by_missing_label_panics() {
        let snaps = SnapshotRecorder::new();
        let _ = &snaps["missing"];
    }

    #[test]
    fn dump_format() {
        let mut sys = Rp2040System::new();
        sys.core0.cpu.r[0] = 42;
        sys.core0.cpu.pc = 0x20000000;

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "init");

        let output = snaps.dump();
        assert!(output.contains("\"init\""));
        assert!(output.contains("PC=0x20000000"));
        assert!(output.contains("R0-R3:"));
    }

    #[test]
    fn cpu_snapshot_sp_follows_mode() {
        let mut cpu = CpuState {
            reg: Registers {
                sp_main: 0x20040000,
                sp_process: 0x20030000,
                control: 0x02, // SPSEL=1
                ..Default::default()
            },
            ..Default::default()
        };
        let snap = CpuSnapshot::from(&cpu);
        assert_eq!(snap.sp(), 0x20030000);

        cpu.mode = ExecMode::Handler;
        let snap = CpuSnapshot::from(&cpu);
        assert_eq!(snap.sp(), 0x20040000);
    }

    #[test]
    fn nvic_state_captured() {
        let mut sys = Rp2040System::new();
        sys.core0.scs.nvic.write_reg(0xE000E100, 0x07); // enable IRQ0-2
        sys.core0.scs.nvic.set_pending(1);

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "nvic");

        assert_eq!(snaps[0].nvic_enabled, 0x07);
        assert_eq!(snaps[0].nvic_pending, 0x02);
        assert_eq!(snaps[0].nvic_active, 0);
    }

    #[test]
    fn probe_unreadable_address_records_none() {
        let sys = Rp2040System::new();
        let mut snaps = SnapshotRecorder::new();
        // 0x10000000 is XIP, not readable via sram().read32()
        snaps.capture_with_probes(&sys, "bad_probe", &[0x10000000, 0x20000000]);

        assert_eq!(snaps[0].probes.len(), 2);
        assert_eq!(snaps[0].probes[0], (0x10000000, None));
        assert_eq!(snaps[0].probes[1], (0x20000000, Some(0)));
    }

    #[test]
    fn dump_shows_nvic_when_only_enabled() {
        let mut sys = Rp2040System::new();
        sys.core0.scs.nvic.write_reg(0xE000E100, 0x07); // enable IRQ0-2, none pending/active

        let mut snaps = SnapshotRecorder::new();
        snaps.capture(&sys, "enabled_only");

        let output = snaps.dump();
        assert!(
            output.contains("NVIC0:"),
            "dump should show NVIC line when IRQs are enabled"
        );
        assert!(output.contains("enabled=0x00000007"));
    }

    #[test]
    fn dump_shows_unreadable_probe() {
        let sys = Rp2040System::new();
        let mut snaps = SnapshotRecorder::new();
        snaps.capture_with_probes(&sys, "probe_fail", &[0x10000000]);

        let output = snaps.dump();
        assert!(output.contains("<unreadable>"));
    }
}
