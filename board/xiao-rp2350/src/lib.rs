//! Seeeduino XIAO RP2350 board profile for the essiun RP2350 emulator.
//!
//! Skeleton for Phase R-0. XIAO RP2350 uses the RP2350 SoC with
//! RGB LED, NeoPixel, and a compact 14-pin header.

pub use essiun_core::time::Tick;
pub use essiun_rp2350 as rp2350;

use essiun_core::board::{BoardControl, BoardSystem, GpioSnapshot, LedStates, LoadResult};
use essiun_rp2350::system::{ArchSel, Rp2350System};

/// Seeeduino XIAO RP2350 board system.
///
/// Skeleton for Phase R-0. Delegates to `Rp2350System` which is itself a stub.
pub struct XiaoRp2350System {
    pub system: Rp2350System,
}

impl XiaoRp2350System {
    pub fn new() -> Self {
        Self {
            system: Rp2350System::new(),
        }
    }

    pub fn with_arch(arch: ArchSel) -> Self {
        Self {
            system: Rp2350System::with_arch(arch),
        }
    }

    pub fn soc(&self) -> &Rp2350System {
        &self.system
    }

    pub fn soc_mut(&mut self) -> &mut Rp2350System {
        &mut self.system
    }
}

impl Default for XiaoRp2350System {
    fn default() -> Self {
        Self::new()
    }
}

impl BoardSystem for XiaoRp2350System {
    fn load_elf(&mut self, _data: &[u8]) -> Result<LoadResult, String> {
        Err("RP2350 ELF loading not yet implemented".to_string())
    }

    fn step_one(&mut self) -> bool {
        false
    }

    fn run_until(&mut self, _limit: Tick) {}

    fn is_halted(&self) -> bool {
        self.system.is_halted()
    }

    fn halt_reason(&self) -> Option<&str> {
        self.system.halt_reason()
    }

    fn current_tick(&self) -> Tick {
        self.system.current_tick()
    }

    fn sys_clk_hz(&self) -> u64 {
        150_000_000
    }

    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.system.uart0.drain_tx(),
            1 => self.system.uart1.drain_tx(),
            _ => Vec::new(),
        }
    }

    fn led_states(&self) -> LedStates {
        // TODO: RGB LED on GPIO17/16/25 (active-low, same as XIAO RP2040)
        LedStates::Rgb {
            red: false,
            green: false,
            blue: false,
        }
    }

    fn gpio_output_state(&self) -> GpioSnapshot {
        // UI-6: previously hard-coded to 0, so the XIAO RP2350 board never
        // surfaced any GPIO activity in the Web UI. Route through the SoC's
        // resolved lo/hi GPIO banks — same wiring as Pico 2 (both wrap
        // `Rp2350System`). Hi bank bit `i` is placed at u64 bit `32 + i`
        // so consumers can slice `output & (1 << gpio)` uniformly.
        let lo_out = u64::from(self.system.resolved_gpio.out());
        let lo_oe = u64::from(self.system.resolved_gpio.oe());
        let hi_out = u64::from(self.system.resolved_gpio_hi.out() & 0xFFFF) << 32;
        let hi_oe = u64::from(self.system.resolved_gpio_hi.oe() & 0xFFFF) << 32;
        GpioSnapshot::<u64> {
            output: lo_out | hi_out,
            output_enable: lo_oe | hi_oe,
            pin_count: 48,
        }
    }

    fn debug_summary(&self) -> String {
        format!(
            "RP2350 XIAO RP2350 (stub) tick={} halted={}",
            self.system.current_tick().0,
            self.system.is_halted(),
        )
    }

    fn profile_json(&self) -> String {
        // Phase UI-4: route through the SoC's ProfileCounters so the JSON
        // schema (total_steps/cpu_steps/…) is always populated. Without the
        // `essiun-rp2350/profile` feature all fields are zero; with the
        // feature they reflect live activity on the step_one hot path.
        self.system.profile.to_json()
    }

    fn dma_snapshot_json(&self) -> String {
        essiun_rp2350::snapshot::dma_snapshot_json(&self.system)
    }

    fn pio_snapshot_json(&self) -> String {
        essiun_rp2350::snapshot::pio_snapshot_json(&self.system)
    }

    fn board_name(&self) -> &'static str {
        // UI-5: canonical selector string matching WebSystem::create.
        "xiao-rp2350"
    }

    fn snapshot_capabilities_json(&self) -> String {
        // UI-5: same RP2350 peripheral shape as Pico 2 (both wrap
        // `Rp2350System`); DebugDrawer sizes its DMA + PIO Tabs from
        // these counts without hard-coding board names.
        r#"{"dma_channels":16,"pio_blocks":3,"pio_sms_per_block":4}"#.to_string()
    }

    fn cpu_registers(&self) -> Box<dyn essiun_core::board::Registers> {
        // Phase UI-1: delegate to the SoC's real Cortex-M33 register
        // snapshot. Shares `Rp2350System` with rp-pico2 so the same
        // r0-r12 / sp / lr / pc / xpsr / mask-regs / s0-s31 / fpscr
        // schema is exposed here.
        self.system.cpu_registers()
    }

    fn read_memory(&self, _addr: u64, _width: essiun_core::assert_dsl::MemWidth) -> Option<u64> {
        // TODO: Phase R-2 — route to Rp2350System memory reads.
        None
    }

    fn rtt_memory(&mut self) -> Option<&mut dyn essiun_core::rtt_poller::RttMemory> {
        // Phase UI-4: same wiring as the Pico 2 — both RP2350 boards share
        // the SoC-level `impl RttMemory for Rp2350System`.
        Some(&mut self.system)
    }

    fn rtt_scan_range(&self) -> Option<core::ops::Range<u32>> {
        // RP2350 SRAM: 520 KB at 0x2000_0000. Shared with the Pico 2 —
        // use the canonical consts so all RP2350 boards stay in lockstep
        // with the poller.
        use essiun_core::rtt_poller::{RP2350_DEFAULT_RTT_SRAM_BASE, RP2350_DEFAULT_RTT_SRAM_END};
        Some(RP2350_DEFAULT_RTT_SRAM_BASE..RP2350_DEFAULT_RTT_SRAM_END)
    }
}

impl BoardControl for XiaoRp2350System {
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        match index {
            0 => self.system.uart0.inject_rx(byte),
            1 => self.system.uart1.inject_rx(byte),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_state() {
        let sys = XiaoRp2350System::new();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), Tick::ZERO);
        assert_eq!(sys.sys_clk_hz(), 150_000_000);
    }

    #[test]
    fn gpio_snapshot_48_pins() {
        let sys = XiaoRp2350System::new();
        let snap = sys.gpio_output_state();
        assert_eq!(snap.pin_count, 48);
    }

    #[test]
    fn gpio_snapshot_reflects_resolved_lo_and_hi_banks() {
        // UI-6 regression: `gpio_output_state()` used to hard-code 0. Prove
        // it now mirrors the SoC's resolved GPIO state on both banks.
        let mut sys = XiaoRp2350System::new();
        sys.system.resolved_gpio.set_out(1 << 25);
        sys.system.resolved_gpio.set_oe(1 << 25);
        sys.system.resolved_gpio_hi.set_out(1 << 8); // hi bit 8 → GPIO40
        sys.system.resolved_gpio_hi.set_oe(1 << 8);
        let snap = sys.gpio_output_state();
        assert_eq!(snap.pin_count, 48);
        assert_eq!(snap.output & (1u64 << 25), 1u64 << 25, "lo bank GPIO25");
        assert_eq!(snap.output & (1u64 << 40), 1u64 << 40, "hi bank GPIO40");
        assert_eq!(snap.output_enable & (1u64 << 25), 1u64 << 25);
        assert_eq!(snap.output_enable & (1u64 << 40), 1u64 << 40);
    }

    #[test]
    fn cpu_registers_exposes_real_arm_schema() {
        use essiun_core::board::{BoardSystem, RegValue};
        let mut sys = XiaoRp2350System::new();
        if let essiun_rp2350::system::CpuCore::Arm(state) = &mut sys.system.core0 {
            state.reg.r[3] = 0xAABB_CCDD;
            state.reg.s[5] = 0x1234_5678;
            state.reg.fpscr = 0xFEED_FACE;
            state.reg.faultmask = true;
        }
        let regs = sys.cpu_registers();
        assert_eq!(regs.arch_name(), "ARMv8-M");
        assert_eq!(regs.get("r3"), Some(RegValue::U32(0xAABB_CCDD)));
        assert_eq!(regs.get("s5"), Some(RegValue::U32(0x1234_5678)));
        assert_eq!(regs.get("fpscr"), Some(RegValue::U32(0xFEED_FACE)));
        assert_eq!(regs.get("faultmask"), Some(RegValue::U32(1)));
    }

    #[test]
    fn rtt_memory_is_wired_for_xiao_rp2350() {
        // UI-4: both RP2350 boards must surface RttMemory via the shared
        // SoC impl; round-trip a tag through SRAM to prove the path.
        use essiun_core::board::BoardSystem;
        let mut sys = XiaoRp2350System::new();
        let rtt = sys
            .rtt_memory()
            .expect("XIAO RP2350 must surface RttMemory");
        let addr = 0x2000_3000u32;
        assert_eq!(rtt.write_memory(addr, b"xiao"), 4);
        let mut buf = [0u8; 4];
        assert_eq!(rtt.read_memory(addr, &mut buf), 4);
        assert_eq!(&buf, b"xiao");
    }

    #[test]
    fn profile_json_includes_total_steps_field() {
        use essiun_core::board::BoardSystem;
        let sys = XiaoRp2350System::new();
        let json = sys.profile_json();
        assert_ne!(json, "{}", "UI-4: stop returning empty dict");
        assert!(json.contains("total_steps"));
    }

    // ---- UI-5: integrated debug snapshot envelope ----

    #[test]
    fn snapshot_all_json_reports_xiao_rp2350_board() {
        use essiun_core::board::BoardSystem;
        let sys = XiaoRp2350System::new();
        let json = sys.snapshot_all_json();
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid envelope JSON");

        assert_eq!(v["board"].as_str(), Some("xiao-rp2350"));
        assert_eq!(v["schema_version"].as_u64(), Some(1));
        assert_eq!(v["capabilities"]["dma_channels"].as_u64(), Some(16));
        assert_eq!(v["capabilities"]["pio_blocks"].as_u64(), Some(3));
        assert_eq!(v["cpu"]["arch_name"].as_str(), Some("ARMv8-M"));
        assert_eq!(v["dma"]["channels"].as_array().unwrap().len(), 16);
        assert_eq!(v["pio"]["blocks"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn rgb_led_default_off() {
        let sys = XiaoRp2350System::new();
        assert_eq!(
            sys.led_states(),
            LedStates::Rgb {
                red: false,
                green: false,
                blue: false,
            }
        );
    }
}
