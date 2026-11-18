//! Raspberry Pi Pico 2 board profile for the essiun RP2350 emulator.
//!
//! This crate provides `Pico2System`, a board-level wrapper around `Rp2350System`
//! with Pico 2-specific fixed wiring: LED on GPIO25, 40-pin header, USB-C.
//!
//! See DESIGN.md §10.11.

pub use essiun_core::time::Tick;
pub use essiun_rp2350 as rp2350;

use essiun_core::board::{
    BoardControl, BoardSystem, GpioSnapshot, LedStates, LoadResult, UartRxAccept,
};
use essiun_rp2350::system::{ArchSel, Rp2350System};

/// GPIO25 — onboard LED (same pin as Pico 1).
const LED_GPIO: u8 = 25;

/// Raspberry Pi Pico 2 board system.
///
/// Phase R-2: delegates to the working single-core `Rp2350System`
/// (LED-blink vertical slice: bus + SIO GPIO + IO_BANK0 + UART).
pub struct Pico2System {
    pub system: Rp2350System,
}

impl Pico2System {
    pub fn new() -> Self {
        Self {
            system: Rp2350System::new(),
        }
    }

    /// LED on GPIO25: true if output-enabled and driven high.
    pub fn led_on(&self) -> bool {
        self.system.resolved_gpio.is_output_high(LED_GPIO)
    }

    pub fn with_arch(arch: ArchSel) -> Self {
        Self {
            system: Rp2350System::with_arch(arch),
        }
    }

    /// Access the underlying SoC (escape hatch, same pattern as PicoSystem).
    pub fn soc(&self) -> &Rp2350System {
        &self.system
    }

    pub fn soc_mut(&mut self) -> &mut Rp2350System {
        &mut self.system
    }
}

impl Default for Pico2System {
    fn default() -> Self {
        Self::new()
    }
}

impl BoardSystem for Pico2System {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        // Full reset (tick, peripherals, halt state) before loading, per
        // the BoardSystem contract — preserving the configured ArchSel
        // (a `with_arch` board must not silently revert to ARM/ARM).
        // The fault policy is host configuration, not SoC state: keep it.
        let fault_policy = self.system.fault_policy();
        self.system = Rp2350System::with_arch(self.system.arch_sel());
        self.system.set_fault_policy(fault_policy);
        let result = self.system.load_elf(data).map_err(|e| format!("{e}"))?;
        Ok(LoadResult {
            segments_loaded: result.segments_loaded,
            bytes_loaded: result.bytes_loaded,
            entry_point: result.entry_point,
        })
    }

    fn step_one(&mut self) -> bool {
        self.system.step_one()
    }

    fn run_until(&mut self, limit: Tick) {
        self.system.run_until(limit);
    }

    fn is_halted(&self) -> bool {
        self.system.is_halted()
    }

    fn halt_reason(&self) -> Option<&str> {
        self.system.halt_reason()
    }

    fn set_fault_policy(&mut self, policy: essiun_core::board::FaultPolicy) -> Result<(), String> {
        self.system.set_fault_policy(policy);
        Ok(())
    }

    fn fault_policy(&self) -> Option<essiun_core::board::FaultPolicy> {
        Some(self.system.fault_policy())
    }

    fn lockup_report(&self) -> Option<essiun_core::board::LockupReport> {
        self.system.lockup_report()
    }

    fn current_tick(&self) -> Tick {
        self.system.current_tick()
    }

    fn sys_clk_hz(&self) -> u64 {
        150_000_000 // 150 MHz
    }

    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.system.periph.uart0.drain_tx(),
            1 => self.system.periph.uart1.drain_tx(),
            _ => Vec::new(),
        }
    }

    fn led_states(&self) -> LedStates {
        LedStates::Single { on: self.led_on() }
    }

    fn gpio_output_state(&self) -> GpioSnapshot {
        // R-2 slice resolves both lo (GPIO0-31) and hi (GPIO32-47) banks
        // via FUNCSEL. Combine into a single 48-bit view: hi bank bit `i`
        // (== GPIO `32 + i`) is placed at bit `32 + i` of the u64 word.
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
        self.system.debug_summary()
    }

    fn profile_json(&self) -> String {
        // Phase UI-4: stop returning the empty `"{}"` placeholder and surface
        // the full ProfileCounters schema. Without the `essiun-rp2350/profile`
        // feature the increments compile to no-ops, so the JSON is the canonical
        // all-zero baseline; with the feature on it carries live counts.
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
        "pico2"
    }

    fn snapshot_capabilities_json(&self) -> String {
        // UI-5: advertise RP2350 peripheral shapes so the Web UI can size
        // its Tabs (16 DMA channels, 3 PIO blocks × 4 SMs each) without
        // hard-coding board names. Keys alphabetical to match the envelope.
        r#"{"dma_channels":16,"pio_blocks":3,"pio_sms_per_block":4}"#.to_string()
    }

    fn cpu_registers(&self) -> Box<dyn essiun_core::board::Registers> {
        // Phase UI-1: delegate to the SoC's real Cortex-M33 register
        // snapshot (r0-r12 / sp / lr / pc / xpsr / primask / basepri /
        // faultmask / control / s0-s31 / fpscr). RISC-V core 0 still
        // returns an empty stub at the SoC layer; see
        // [`Rp2350System::cpu_registers`].
        self.system.cpu_registers()
    }

    fn read_memory(&self, addr: u64, width: essiun_core::assert_dsl::MemWidth) -> Option<u64> {
        self.system.read_memory_u64(addr, width)
    }

    fn rtt_capability(&mut self) -> Option<essiun_core::rtt_poller::RttCapability<'_>> {
        // UI-4.5 (c): scan window + accessor advertised together, so the
        // bridge can never report "RTT available" while one half is
        // missing.
        //
        // RP2350 SRAM: 520 KB at 0x2000_0000 (datasheet §2.2) via the
        // canonical `RttScanRange::rp2350()` so all RP2350 boards stay in
        // lockstep with the poller — UI-4.5 fixed the earlier silent drop
        // of control blocks beyond the RP2040-shaped 264 KB window.
        // Phase UI-4: `Rp2350System` implements `RttMemory` directly (not
        // via the `DebugTarget` blanket, see soc/rp2350/src/system.rs).
        Some(essiun_core::rtt_poller::RttCapability {
            scan_range: essiun_core::rtt_poller::RttScanRange::rp2350(),
            memory: &mut self.system,
        })
    }
}

impl BoardControl for Pico2System {
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        match index {
            0 => self.system.periph.uart0.inject_rx(byte),
            1 => self.system.periph.uart1.inject_rx(byte),
            _ => {}
        }
    }

    fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> UartRxAccept {
        self.system.push_uart_rx_paced(index, byte)
    }

    fn set_uart_rx_baud_override(&mut self, index: u8, baud: Option<u32>) {
        self.system.set_uart_rx_baud_override(index, baud);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pico2_default_state() {
        let sys = Pico2System::new();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), Tick::ZERO);
        assert_eq!(sys.sys_clk_hz(), 150_000_000);
    }

    #[test]
    fn pico2_gpio_snapshot_48_pins() {
        let sys = Pico2System::new();
        let snap = sys.gpio_output_state();
        assert_eq!(snap.pin_count, 48);
    }

    #[test]
    fn pico2_gpio_snapshot_separates_lo_and_hi_banks() {
        // UI-6: the u64 snapshot must slice lo (GPIO0-31) and hi
        // (GPIO32-47) into their canonical bit positions so the frontend
        // can `(output & (1 << gpio))` uniformly across banks.
        let mut sys = Pico2System::new();
        sys.system.resolved_gpio.set_out(1 << 25); // GPIO25 (LED)
        sys.system.resolved_gpio.set_oe(1 << 25);
        sys.system.resolved_gpio_hi.set_out(1 << 0); // hi bit 0 → GPIO32
        sys.system.resolved_gpio_hi.set_oe(1 << 0);
        let snap = sys.gpio_output_state();
        assert_eq!(snap.output & (1u64 << 25), 1u64 << 25, "GPIO25 lo bank");
        assert_eq!(snap.output & (1u64 << 32), 1u64 << 32, "GPIO32 hi bank");
        assert_eq!(snap.output_enable & (1u64 << 25), 1u64 << 25);
        assert_eq!(snap.output_enable & (1u64 << 32), 1u64 << 32);
    }

    #[test]
    fn pico2_uart_drain() {
        let mut sys = Pico2System::new();
        sys.system.periph.uart0.inject_rx(b'A');
        sys.push_uart_rx(1, b'B');
        // RX injection doesn't affect TX drain
        assert!(sys.drain_uart_tx(0).is_empty());
        assert!(sys.drain_uart_tx(1).is_empty());
    }

    #[test]
    fn pico2_elf_not_yet() {
        let mut sys = Pico2System::new();
        assert!(sys.load_elf(&[]).is_err());
    }

    #[test]
    fn pico2_cpu_registers_exposes_real_arm_schema() {
        use essiun_core::board::{BoardSystem, RegValue};
        let mut sys = Pico2System::new();
        // Seed a few core/FPU registers so we can verify bit-exact pass-through.
        if let essiun_rp2350::system::CpuCore::Arm(state) = &mut sys.system.core0 {
            state.reg.r[0] = 0x1234_5678;
            state.reg.sp_main = 0x2004_0000;
            state.reg.pc = 0x2000_1000;
            state.reg.primask = true;
            state.reg.basepri = 0xC0;
            state.reg.s[0] = 0x1234_5678;
            state.reg.s[31] = 0xCAFE_BABE;
            state.reg.fpscr = 0xDEAD_BEEF;
        }

        let regs = sys.cpu_registers();
        // UI-1 requirement: arch_name is the real ARMv8-M file, not a stub,
        // and is distinct from the RP2040 Cortex-M0+ "ARM".
        assert_eq!(regs.arch_name(), "ARMv8-M");
        assert_eq!(regs.get("r0"), Some(RegValue::U32(0x1234_5678)));
        assert_eq!(regs.get("R0"), Some(RegValue::U32(0x1234_5678)));
        assert_eq!(regs.get("sp"), Some(RegValue::U32(0x2004_0000)));
        assert_eq!(regs.get("pc"), Some(RegValue::U32(0x2000_1000)));
        assert!(regs.get("xpsr").is_some());
        assert_eq!(regs.get("primask"), Some(RegValue::U32(1)));
        assert_eq!(regs.get("basepri"), Some(RegValue::U32(0xC0)));
        assert_eq!(regs.get("faultmask"), Some(RegValue::U32(0)));
        assert_eq!(regs.get("control"), Some(RegValue::U32(0)));
        assert_eq!(regs.get("s0"), Some(RegValue::U32(0x1234_5678)));
        assert_eq!(regs.get("s31"), Some(RegValue::U32(0xCAFE_BABE)));
        assert_eq!(regs.get("fpscr"), Some(RegValue::U32(0xDEAD_BEEF)));
        assert_eq!(regs.get("not-a-reg"), None);

        // Schema includes FPU regs.
        let names: Vec<&'static str> = regs.iter_entries().iter().map(|e| e.name).collect();
        assert!(names.contains(&"s0"));
        assert!(names.contains(&"s31"));
        assert!(names.contains(&"fpscr"));
        assert!(names.contains(&"primask"));
        // 13 GPRs + sp/lr/pc/xpsr + 4 masks + it_state + 32 FPU + fpscr = 55
        assert_eq!(names.len(), 55);
    }

    #[test]
    fn pico2_cpu_registers_riscv_core0_is_stub() {
        use essiun_core::board::BoardSystem;
        use essiun_rp2350::system::{Arch, ArchSel};
        let sys = Pico2System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::Arm,
        });
        let regs = sys.cpu_registers();
        // RISC-V core 0 still falls back to the stub (UI-1 keeps RISC-V
        // unimplemented; only ARM is wired through).
        assert_eq!(regs.arch_name(), "RISC-V Hazard3 (stub)");
        assert!(regs.get("r0").is_none());
        assert!(regs.iter_entries().is_empty());
    }

    // ---- UI-3: DMA + PIO snapshot JSON exporters ----

    #[test]
    fn dma_snapshot_json_parses_with_expected_shape() {
        let sys = Pico2System::new();
        let json = sys.dma_snapshot_json();
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        let channels = parsed["channels"].as_array().expect("channels is array");
        assert_eq!(channels.len(), 16, "RP2350 has 16 DMA channels");
        // Every channel slot present with all required fields.
        for (idx, ch) in channels.iter().enumerate() {
            assert!(ch["read_addr"].is_number(), "ch{idx}.read_addr");
            assert!(ch["write_addr"].is_number(), "ch{idx}.write_addr");
            assert!(ch["trans_count"].is_number(), "ch{idx}.trans_count");
            assert!(ch["ctrl"].is_number(), "ch{idx}.ctrl");
            assert!(ch["busy"].is_boolean(), "ch{idx}.busy");
            assert!(ch["en"].is_boolean(), "ch{idx}.en");
            assert!(ch["remaining"].is_number(), "ch{idx}.remaining");
        }
        assert!(parsed["intr"].is_number(), "intr");
        let ints = parsed["ints"].as_array().expect("ints is array");
        assert_eq!(ints.len(), 4, "INTS0..3 (4 IRQ lines)");
    }

    #[test]
    fn dma_snapshot_json_reflects_register_writes() {
        use essiun_rp_common::write_kind::WriteKind;
        let mut sys = Pico2System::new();
        // Channel 0 READ_ADDR = 0xDEAD_BEEF — must surface through the
        // BoardSystem JSON path.
        sys.system
            .dma
            .write_reg(0x00, 0xDEAD_BEEF, WriteKind::Normal);
        // Channel 12 (RP2350-only) WRITE_ADDR for stride coverage.
        sys.system
            .dma
            .write_reg(12 * 0x40 + 0x04, 0xCAFE_BABE, WriteKind::Normal);

        let json = sys.dma_snapshot_json();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(
            parsed["channels"][0]["read_addr"].as_u64(),
            Some(0xDEAD_BEEF)
        );
        assert_eq!(
            parsed["channels"][12]["write_addr"].as_u64(),
            Some(0xCAFE_BABE)
        );
    }

    #[test]
    fn pio_snapshot_json_parses_with_expected_shape() {
        let sys = Pico2System::new();
        let json = sys.pio_snapshot_json();
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        let blocks = parsed["blocks"].as_array().expect("blocks is array");
        assert_eq!(blocks.len(), 3, "PIO0/1/2");
        for (b_idx, blk) in blocks.iter().enumerate() {
            for field in [
                "ctrl", "fstat", "flevel", "intr", "ints0", "ints1", "gpio_out", "gpio_oe",
            ] {
                assert!(blk[field].is_number(), "block{b_idx}.{field}");
            }
            let sms = blk["sms"].as_array().expect("sms is array");
            assert_eq!(sms.len(), 4, "block{b_idx} has 4 state machines");
            for (s_idx, sm) in sms.iter().enumerate() {
                assert!(sm["pc"].is_number(), "block{b_idx}.sm{s_idx}.pc");
                assert!(sm["clkdiv"].is_number(), "block{b_idx}.sm{s_idx}.clkdiv");
                assert!(
                    sm["execctrl"].is_number(),
                    "block{b_idx}.sm{s_idx}.execctrl"
                );
                assert!(sm["shiftctrl"].is_number());
                assert!(sm["pinctrl"].is_number());
                assert!(sm["enabled"].is_boolean());
                assert!(sm["tx_level"].is_number());
                assert!(sm["rx_level"].is_number());
            }
        }
    }

    #[test]
    fn pio_snapshot_json_reflects_sm_enable_and_pc() {
        use essiun_core::time::Tick;
        let mut sys = Pico2System::new();
        sys.system.periph.pio0.sm[2].pc = 19;
        sys.system.periph.pio0.set_ctrl(0b0100, Tick(0)); // enable SM2
        sys.system.periph.pio1.set_ctrl(0b1000, Tick(0)); // enable SM3

        let json = sys.pio_snapshot_json();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["blocks"][0]["sms"][2]["pc"].as_u64(), Some(19));
        assert_eq!(
            parsed["blocks"][0]["sms"][2]["enabled"].as_bool(),
            Some(true)
        );
        assert_eq!(
            parsed["blocks"][0]["sms"][0]["enabled"].as_bool(),
            Some(false)
        );
        assert_eq!(
            parsed["blocks"][1]["sms"][3]["enabled"].as_bool(),
            Some(true)
        );
    }

    #[test]
    fn snapshot_json_callable_through_board_system_trait() {
        // Bind to the trait object so the trait method (not an inherent
        // shadow) is the call site — protects against accidental future
        // shadowing in `impl Pico2System`.
        use essiun_core::board::BoardSystem;
        let sys = Pico2System::new();
        let board: &dyn BoardSystem = &sys;
        let dma: serde_json::Value =
            serde_json::from_str(&board.dma_snapshot_json()).expect("dma JSON");
        let pio: serde_json::Value =
            serde_json::from_str(&board.pio_snapshot_json()).expect("pio JSON");
        assert_eq!(dma["channels"].as_array().unwrap().len(), 16);
        assert_eq!(pio["blocks"].as_array().unwrap().len(), 3);
    }

    // ---- UI-4: RTT wiring + ProfileCounters routing ----

    #[test]
    fn rtt_capability_is_wired_and_round_trips_sram() {
        use essiun_core::board::BoardSystem;
        use essiun_core::rtt_poller::RttScanRange;
        let mut sys = Pico2System::new();
        let cap = sys
            .rtt_capability()
            .expect("UI-4: Pico2 must surface an RTT capability");

        // UI-4.5 (c): the window travels with the accessor, so a board
        // cannot advertise memory access without the matching geometry.
        assert_eq!(cap.scan_range, RttScanRange::rp2350());

        let addr = 0x2000_2000u32;
        let payload: &[u8] = b"defmt-cb";
        assert_eq!(cap.memory.write_memory(addr, payload), payload.len());
        let mut buf = [0u8; 8];
        assert_eq!(cap.memory.read_memory(addr, &mut buf), payload.len());
        assert_eq!(&buf, payload);
    }

    #[test]
    fn rtt_capability_covers_the_full_rp2350_sram() {
        // Regression for the UI-4.5 silent-drop bug: the advertised window
        // must reach the upper SRAM half (0x2004_0000+), not stop at the
        // RP2040-shaped 264 KB boundary.
        use essiun_core::board::BoardSystem;
        let mut sys = Pico2System::new();
        let range = sys
            .rtt_capability()
            .map(|cap| cap.scan_range)
            .expect("Pico2 advertises RTT");
        assert_eq!(range.sram_base, 0x2000_0000);
        assert_eq!(range.sram_size, 520 * 1024);
        assert!(range.sram_base + range.sram_size > 0x2004_2000);
    }

    #[test]
    fn profile_json_is_no_longer_empty_dict() {
        use essiun_core::board::BoardSystem;
        let sys = Pico2System::new();
        let json = sys.profile_json();
        assert_ne!(
            json, "{}",
            "UI-4: profile_json must surface the full schema, not a placeholder"
        );
        let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert!(
            parsed["total_steps"].is_number(),
            "schema must include total_steps"
        );
        assert!(parsed["cpu_steps"].is_number());
        assert!(parsed["gpio_resolves"].is_number());
        assert!(parsed["irq_checks"].is_number());
        assert!(parsed["irq_entries"].is_number());
        assert!(parsed["timer_settles"].is_number());
    }

    #[test]
    fn rtt_capability_callable_through_board_system_trait_object() {
        // The web bridge / CLI hold a `&mut dyn BoardSystem`; protect
        // against any future inherent shadowing that would hide the trait
        // method from trait-object callers.
        use essiun_core::board::BoardSystem;
        let mut sys = Pico2System::new();
        let board: &mut dyn BoardSystem = &mut sys;
        assert!(board.rtt_capability().is_some());
    }

    // ---- UI-5: integrated debug snapshot envelope ----

    #[test]
    fn snapshot_all_json_envelope_shape_for_pico2() {
        use essiun_core::board::BoardSystem;
        let sys = Pico2System::new();
        let json = sys.snapshot_all_json();
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid envelope JSON");

        // Top-level key set + alphabetical order (BTreeMap-backed).
        let top: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            top,
            [
                "board",
                "capabilities",
                "cpu",
                "dma",
                "pio",
                "profile",
                "schema_version",
                "tick",
            ]
        );

        assert_eq!(v["schema_version"].as_u64(), Some(1));
        assert_eq!(v["board"].as_str(), Some("pico2"));
        assert_eq!(v["tick"].as_u64(), Some(0));

        // Capabilities advertise RP2350 shape.
        assert_eq!(v["capabilities"]["dma_channels"].as_u64(), Some(16));
        assert_eq!(v["capabilities"]["pio_blocks"].as_u64(), Some(3));
        assert_eq!(v["capabilities"]["pio_sms_per_block"].as_u64(), Some(4));

        // DMA/PIO sub-envelopes.
        assert_eq!(v["dma"]["channels"].as_array().unwrap().len(), 16);
        assert_eq!(v["pio"]["blocks"].as_array().unwrap().len(), 3);
        for blk in v["pio"]["blocks"].as_array().unwrap() {
            assert_eq!(blk["sms"].as_array().unwrap().len(), 4);
        }

        // CPU section: ARMv8-M schema pinned in UI-1 (55 entries).
        assert_eq!(v["cpu"]["arch_name"].as_str(), Some("ARMv8-M"));
        assert!(v["cpu"]["pc_byte_addr"].is_number());
        let regs = v["cpu"]["registers"].as_array().unwrap();
        assert_eq!(regs.len(), 55, "UI-1 pins ARMv8-M schema at 55 entries");
        // Every entry carries all three fields with the expected shape.
        for entry in regs {
            assert!(entry["bit_width"].is_number());
            assert!(entry["name"].is_string());
            assert!(entry["value"].is_number());
        }

        // Profile section: the full RP2350 counters schema, not "{}".
        assert!(v["profile"]["total_steps"].is_number());
    }

    #[test]
    fn snapshot_all_json_envelope_byte_prefix_pinned() {
        // UI-5: byte-prefix golden so a preserve_order flip surfaces here
        // instead of silently drifting the wire schema. Pico2 at reset:
        // tick=0, all DMA/PIO/CPU sections identity-shaped.
        use essiun_core::board::BoardSystem;
        let sys = Pico2System::new();
        let json = sys.snapshot_all_json();
        assert!(
            json.starts_with(
                r#"{"board":"pico2","capabilities":{"dma_channels":16,"pio_blocks":3,"pio_sms_per_block":4},"cpu":{"arch_name":"ARMv8-M","#
            ),
            "envelope prefix drifted: {json}"
        );
    }

    #[test]
    fn snapshot_all_json_callable_via_trait_object() {
        // Web bridge stores boards behind `Box<dyn WebBoard>` — protect
        // against future inherent shadowing that would hide the trait
        // impl from trait-object callers.
        use essiun_core::board::BoardSystem;
        let sys = Pico2System::new();
        let board: &dyn BoardSystem = &sys;
        let v: serde_json::Value =
            serde_json::from_str(&board.snapshot_all_json()).expect("envelope");
        assert_eq!(v["board"].as_str(), Some("pico2"));
    }

    #[test]
    fn load_elf_preserves_arch_selection() {
        use essiun_rp2350::system::{Arch, CpuCore};
        let mut sys = Pico2System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::Arm,
        });
        // Invalid ELF: load fails, but even the reset path must keep ArchSel.
        let _ = sys.load_elf(&[]);
        assert!(matches!(sys.system.core0, CpuCore::RiscV));
        assert!(matches!(sys.system.core1, CpuCore::Arm(_)));
    }

    #[test]
    fn fault_policy_is_selectable_and_survives_load_elf() {
        use essiun_core::board::{BoardSystem, FaultPolicy};
        let mut sys = Pico2System::new();
        let board: &mut dyn BoardSystem = &mut sys;
        assert_eq!(board.fault_policy(), Some(FaultPolicy::Deliver));
        board
            .set_fault_policy(FaultPolicy::HaltBeforeDelivery)
            .unwrap();
        let _ = board.load_elf(&[]);
        assert_eq!(board.fault_policy(), Some(FaultPolicy::HaltBeforeDelivery));
        assert_eq!(sys.system.fault_policy(), FaultPolicy::HaltBeforeDelivery);
    }

    #[test]
    fn lockup_report_through_the_trait() {
        use essiun_core::board::BoardSystem;
        use essiun_rp2350::system::CpuCore;
        let mut sys = Pico2System::new();
        // UDF in SRAM; VTOR = 0 (zeroed boot ROM): the escalated HardFault
        // enters vector 0 with T = 0 and locks up on INVSTATE.
        sys.system
            .bus
            .sram_mut()
            .load(0x2000_0000, &0xDE00u16.to_le_bytes());
        if let CpuCore::Arm(state) = &mut sys.system.core0 {
            state.reg.pc = 0x2000_0000;
            state.reg.sp_main = 0x2004_0000;
        }
        let board: &mut dyn BoardSystem = &mut sys;
        assert!(board.lockup_report().is_none());
        for _ in 0..4 {
            if !board.step_one() {
                break;
            }
        }
        assert!(board.is_halted());
        let r = board.lockup_report().expect("lockup report");
        assert_eq!(r.core, 0);
        assert_eq!(r.active_exception, 3);
        assert_eq!(r.active_name, "HardFault");
        assert_eq!(r.cause, "UsageFault(INVSTATE)");
        assert_eq!(r.pc, 0);
        assert_eq!(r.cfsr, (1 << 16) | (1 << 17), "UNDEFINSTR | INVSTATE");
        assert_eq!(r.hfsr, 1 << 30, "FORCED");
        assert_eq!((r.bfar, r.mmfar), (None, None));
        assert!(r.to_string().contains("core0 lockup in HardFault"), "{r}");
    }
}
