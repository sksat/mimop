//! Raspberry Pi Pico 2 board profile for the mimop RP2350 emulator.
//!
//! This crate provides `Pico2System`, a board-level wrapper around `Rp2350System`
//! with Pico 2-specific fixed wiring: LED on GPIO25, 40-pin header, USB-C.
//!
//! See DESIGN.md §10.11.

pub mod state;

pub use mimop_core::time::Tick;
pub use mimop_rp2350 as rp2350;

use mimop_core::board::{BoardSystem, GpioSnapshot, LedStates, LoadResult, UartRxAccept};
use mimop_rp2350::system::{ArchSel, Rp2350System};

/// GPIO25 — onboard LED (same pin as Pico 1).
const LED_GPIO: u8 = 25;
const HOST_DRIVE_MASK: u64 = (1u64 << 30) - 1;

/// Raspberry Pi Pico 2 board: a thin wrapper that delegates to
/// [`Rp2350System`] and adds the GPIO25 LED.
pub struct Pico2System {
    pub system: Rp2350System,
    host_drive: mimop_core::board_io::GpioDrive,
    host_adc: [Option<u32>; 4],
    firmware_fingerprint: Option<[u8; 32]>,
}

/// Default Pico 2 silicon: RP2350A QFN60, stepping A4.
/// Both boards use RP2350A (RP2350B is QFN80). RP2350 datasheet Appendix C
/// lists A4 ROM and CHIP_ID revision 3; 2024 launch units shipped A2 and can
/// be selected with `--revision a2`. Vendors do not publish per-unit stepping.
pub const DEFAULT_VARIANT: mimop_rp_common::errata::ChipVariant =
    mimop_rp_common::errata::ChipVariant::rp2350_default();

impl Pico2System {
    /// SHA-256 of the exact firmware image bytes passed to the loader.
    pub fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        self.firmware_fingerprint
    }

    /// Record the firmware image provenance used in a saved-state header.
    pub fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        self.firmware_fingerprint = fingerprint;
    }

    pub fn with_errata(
        config: mimop_rp_common::errata::ErrataConfig,
    ) -> Result<Self, mimop_rp_common::errata::ErrataError> {
        let system = Rp2350System::with_errata(config)?;
        let mut board = Self::new();
        board.system = system;
        Ok(board)
    }
    pub fn with_boot_mode(mode: mimop_rp2350::bootrom::BootMode) -> Result<Self, String> {
        let mut board = Self::new();
        board.system.set_boot_mode(mode)?;
        Ok(board)
    }

    pub fn new() -> Self {
        Self {
            system: Rp2350System::with_errata(mimop_rp_common::errata::ErrataConfig::new(
                DEFAULT_VARIANT,
            ))
            .expect("board default variant"),
            host_drive: mimop_core::board_io::GpioDrive::default(),
            host_adc: [None; 4],
            firmware_fingerprint: None,
        }
    }

    /// LED on GPIO25: true if output-enabled and driven high.
    pub fn led_on(&self) -> bool {
        self.system.resolved_gpio.is_output_high(LED_GPIO)
    }

    pub fn with_arch(arch: ArchSel) -> Self {
        Self {
            firmware_fingerprint: None,
            system: Rp2350System::with_arch_and_errata(
                arch,
                mimop_rp_common::errata::ErrataConfig::new(DEFAULT_VARIANT),
            )
            .expect("board default variant"),
            host_drive: mimop_core::board_io::GpioDrive::default(),
            host_adc: [None; 4],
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

impl mimop_core::board::BoardDebug for Pico2System {
    fn profile(&self) -> mimop_core::board::Profile<'_> {
        mimop_core::board::Profile::Counters(&self.system.profile)
    }
    fn cpu_registers(&self) -> Box<dyn mimop_core::board::Registers> {
        self.system.cpu_registers()
    }
    fn read_memory(&self, addr: u64, width: mimop_core::assert_dsl::MemWidth) -> Option<u64> {
        self.system.read_memory_u64(addr, width)
    }
}
impl BoardSystem for Pico2System {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        self.system.reset_for_load()?;
        self.system
            .set_gpio_drive(self.host_drive.drive, self.host_drive.level);
        for (channel, millivolts) in self.host_adc.iter().enumerate() {
            if let Some(mv) = millivolts {
                self.system.periph.set_adc_channel_mv(channel, *mv);
            }
        }
        let result = self.system.load_elf(data).map_err(|e| format!("{e}"))?;
        self.firmware_fingerprint = Some(mimop_core::state::firmware_fingerprint(data));
        Ok(LoadResult {
            segments_loaded: result.segments_loaded,
            bytes_loaded: result.bytes_loaded,
            entry_point: result.entry_point,
        })
    }

    fn step_one(&mut self) -> bool {
        self.system.step_one()
    }

    fn step_one_observed(
        &mut self,
        obs: &mut dyn mimop_core::exec_observe::ExecObserver,
    ) -> Result<bool, String> {
        Ok(self.system.step_one_observed(obs))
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

    fn set_fault_policy(&mut self, policy: mimop_core::board::FaultPolicy) -> Result<(), String> {
        self.system.set_fault_policy(policy);
        Ok(())
    }

    fn fault_policy(&self) -> Option<mimop_core::board::FaultPolicy> {
        Some(self.system.fault_policy())
    }

    fn set_mmio_policy(&mut self, policy: mimop_core::board::MmioPolicy) -> Result<(), String> {
        self.system.set_mmio_policy(policy);
        Ok(())
    }

    fn mmio_policy(&self) -> Option<mimop_core::board::MmioPolicy> {
        Some(self.system.mmio_policy())
    }

    fn lenient_mmio_warning_count(&self) -> usize {
        self.system.lenient_mmio_warning_count()
    }

    fn lenient_mmio_warnings_from(&self, start: usize) -> Vec<String> {
        self.system.lenient_mmio_warnings_from(start)
    }

    fn lenient_mmio_warnings(&self) -> Vec<String> {
        self.system.lenient_mmio_warnings()
    }

    fn lockup_report(&self) -> Option<mimop_core::board::LockupReport> {
        self.system.lockup_report()
    }

    fn current_tick(&self) -> Tick {
        self.system.current_tick()
    }

    fn sys_clk_hz(&self) -> u64 {
        150_000_000 // 150 MHz
    }

    fn debug_summary(&self) -> String {
        self.system.debug_summary()
    }

    fn board_name(&self) -> &'static str {
        // Must match the selector string in WebSystem::create.
        "pico2"
    }

    fn rtt_capability(&mut self) -> Option<mimop_core::rtt_poller::RttCapability<'_>> {
        // Scan window and accessor are advertised together, so the bridge
        // can never report "RTT available" while one half is missing.
        // `RttScanRange::rp2350()` (520 KB SRAM at 0x2000_0000, datasheet
        // §2.2) is shared so all RP2350 boards stay in lockstep with the
        // poller; an RP2040-sized 264 KB window would miss control blocks.
        // `Rp2350System` implements `RttMemory` directly, not via the
        // `DebugTarget` blanket (see soc/rp2350/src/system.rs).
        Some(mimop_core::rtt_poller::RttCapability {
            scan_range: mimop_core::rtt_poller::RttScanRange::rp2350(),
            memory: &mut self.system,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimop_core::board::{BoardDebug, BoardInput, BoardSignals};

    #[test]
    fn load_reset_preserves_variant_and_override() {
        use mimop_rp_common::errata::{
            ChipVariant, ErrataConfig, Override, Package, Rp2350Stepping, Stepping,
        };
        let variant =
            ChipVariant::new(Stepping::Rp2350(Rp2350Stepping::A2), Package::Qfn60).unwrap();
        let mut board = Pico2System::with_errata(
            ErrataConfig::new(variant).with_override("RP2350-E8", Override::ForceOff),
        )
        .unwrap();
        board.system.step_one();
        let _ = BoardSystem::load_elf(&mut board, &[]);
        // Tick 0 proves the SoC was rebuilt rather than kept as constructed.
        assert_eq!(board.system.current_tick(), Tick(0));
        assert_eq!(board.system.periph.sysctrl.sysinfo.read(0), 0x2000_4927);
        assert_eq!(board.system.bus.rom().read8(0x13), Some(2));
        assert!(!board.system.errata().has(mimop_rp2350::errata::RP2350_E8));
        assert_eq!(board.system.errata_config().variant, variant);
    }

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
        // The u64 snapshot must slice lo (GPIO0-31) and hi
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
        use mimop_core::board::{BoardDebug, RegValue};
        let mut sys = Pico2System::new();
        // Seed a few core/FPU registers so we can verify bit-exact pass-through.
        if let mimop_rp2350::system::CpuCore::Arm(state) = &mut sys.system.core0 {
            state.reg.r[0] = 0x1234_5678;
            state.reg.set_sp_main(0x2004_0000);
            state.reg.set_pc(0x2000_1000);
            state.reg.primask = true;
            state.reg.basepri = 0xC0;
            state.reg.s[0] = 0x1234_5678;
            state.reg.s[31] = 0xCAFE_BABE;
            state.reg.fpscr = 0xDEAD_BEEF;
        }

        let regs = sys.cpu_registers();
        // arch_name must be distinct from the RP2040 Cortex-M0+ "ARM".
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

        let names: Vec<&'static str> = regs.iter_entries().iter().map(|e| e.name).collect();
        assert!(names.contains(&"s0"));
        assert!(names.contains(&"s31"));
        assert!(names.contains(&"fpscr"));
        assert!(names.contains(&"primask"));
        // 13 GPRs + sp/lr/pc/xpsr + 4 masks + it_state + 32 FPU + fpscr = 55
        assert_eq!(names.len(), 55);
    }

    #[test]
    fn pico2_cpu_registers_riscv_core0() {
        use mimop_rp2350::system::{Arch, ArchSel};
        let sys = Pico2System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::Arm,
        });
        let regs = sys.cpu_registers();
        assert_eq!(regs.arch_name(), "RISC-V Hazard3");
        assert!(regs.get("r0").is_none());
        assert!(regs.get("a0").is_some());
    }

    #[test]
    fn rtt_capability_is_wired_and_round_trips_sram() {
        use mimop_core::board::BoardSystem;
        use mimop_core::rtt_poller::RttScanRange;
        let mut sys = Pico2System::new();
        let cap = sys
            .rtt_capability()
            .expect("UI-4: Pico2 must surface an RTT capability");

        // The window travels with the accessor, so a board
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
        // Regression: the advertised window must reach the upper SRAM half
        // (0x2004_0000+), not stop at the RP2040-shaped 264 KB boundary.
        use mimop_core::board::BoardSystem;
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
    fn rtt_capability_callable_through_board_system_trait_object() {
        // The web bridge / CLI hold a `&mut dyn BoardSystem`; protect
        // against any future inherent shadowing that would hide the trait
        // method from trait-object callers.
        use mimop_core::board::BoardSystem;
        let mut sys = Pico2System::new();
        let board: &mut dyn BoardSystem = &mut sys;
        assert!(board.rtt_capability().is_some());
    }

    #[test]
    fn load_elf_preserves_arch_selection() {
        use mimop_rp2350::system::{Arch, CpuCore};
        let mut sys = Pico2System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::Arm,
        });
        // Invalid ELF: load fails, but even the reset path must keep ArchSel.
        let _ = sys.load_elf(&[]);
        assert!(matches!(sys.system.core0, CpuCore::RiscV(_)));
        assert!(matches!(sys.system.core1, CpuCore::Arm(_)));
    }

    #[test]
    fn fault_policy_is_selectable_and_survives_load_elf() {
        use mimop_core::board::{BoardSystem, FaultPolicy};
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
    fn mmio_policy_is_selectable_and_survives_load_elf() {
        use mimop_core::board::{BoardSystem, MmioPolicy};
        let mut sys = Pico2System::new();
        let board: &mut dyn BoardSystem = &mut sys;
        assert_eq!(board.mmio_policy(), Some(MmioPolicy::Strict));
        board.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        assert!(board.lenient_mmio_warnings().is_empty());

        let _ = board.load_elf(&[]);
        assert_eq!(board.mmio_policy(), Some(MmioPolicy::Lenient));
        assert_eq!(sys.system.mmio_policy(), MmioPolicy::Lenient);
    }

    #[test]
    fn lockup_report_through_the_trait() {
        use mimop_core::board::BoardSystem;
        use mimop_rp2350::system::CpuCore;
        let mut sys = Pico2System::new();
        // UDF in SRAM; VTOR = 0 (zeroed boot ROM): the escalated HardFault
        // enters vector 0 with T = 0 and locks up on INVSTATE.
        sys.system
            .bus
            .sram_mut()
            .load(0x2000_0000, &0xDE00u16.to_le_bytes());
        if let CpuCore::Arm(state) = &mut sys.system.core0 {
            state.reg.set_pc(0x2000_0000);
            state.reg.set_sp_main(0x2004_0000);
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

#[cfg(test)]
mod board_io_contract_tests {
    use super::*;
    use mimop_core::board_io::{BoardInput, BoardSignals, GpioDrive, InputError};

    #[test]
    fn register_fault_capabilities_follow_core_architecture() {
        use mimop_rp2350::system::Arch;

        for (arch, expected_cores) in [
            (ArchSel::default(), vec![0, 1]),
            (
                ArchSel {
                    core0: Arch::RiscV,
                    core1: Arch::Arm,
                },
                vec![1],
            ),
            (
                ArchSel {
                    core0: Arch::Arm,
                    core1: Arch::RiscV,
                },
                vec![0],
            ),
            (
                ArchSel {
                    core0: Arch::RiscV,
                    core1: Arch::RiscV,
                },
                vec![],
            ),
        ] {
            let board = Pico2System::with_arch(arch);
            let registers = board.fault_capabilities().registers;
            assert_eq!(
                registers.iter().map(|(core, _)| *core).collect::<Vec<_>>(),
                expected_cores
            );
            for (_, names) in registers {
                assert_eq!(names, mimop_core::fault::arm_register_names());
            }
        }
    }

    #[test]
    fn host_drive_and_release_are_sampled_and_reported() {
        let mut board = Pico2System::new();
        assert_eq!(board.input_capabilities().gpio_drive_mask, (1u64 << 30) - 1);
        assert_eq!(board.pin_by_name("GP30"), None);
        board.drive_gpio(2, Some(true)).unwrap();
        assert_eq!(
            board.external_gpio_drive(),
            GpioDrive { drive: 4, level: 4 }
        );
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
        board.drive_gpio(2, Some(false)).unwrap();
        assert_eq!(board.gpio_pad_levels().unwrap() & 4, 0);
        board.drive_gpio(2, None).unwrap();
        assert_eq!(board.external_gpio_drive(), GpioDrive::default());
        assert!(matches!(
            board.drive_gpio(30, Some(true)),
            Err(InputError::InvalidArgument(_))
        ));
        assert_eq!(board.external_gpio_drive(), GpioDrive::default());
        assert!(matches!(
            board.drive_gpio(48, Some(true)),
            Err(InputError::InvalidArgument(_))
        ));
        assert!(!board.input_capabilities().reset);
        assert!(matches!(board.reset(), Err(InputError::Unsupported(_))));
    }

    #[test]
    fn aliases_and_uart_capabilities_match_board() {
        let board = Pico2System::new();
        assert_eq!(board.pin_by_name("GP2"), Some(2));
        assert_eq!(board.pin_label(2), "gpio2");
        assert_eq!(board.input_capabilities().paced_uart_ports, 3);
        assert_eq!(board.uart_tx_line_config(7), None);
    }
}

impl mimop_core::board_io::BoardInput for Pico2System {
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
    fn push_uart_rx_paced_error(
        &mut self,
        index: u8,
        byte: u8,
        error: mimop_core::fault::UartLineError,
    ) -> mimop_core::board::UartRxAccept {
        self.system.push_uart_rx_paced_error(index, byte, error)
    }

    fn set_uart_rx_baud_override(&mut self, index: u8, baud: Option<u32>) {
        self.system.set_uart_rx_baud_override(index, baud);
    }

    fn bus_component_support(&self) -> bool {
        true
    }
    fn attach_bus_component(
        &mut self,
        spec: &mimop_core::bus_component::BusComponentSpec,
    ) -> Result<usize, mimop_core::board_io::InputError> {
        self.system
            .periph
            .attach_bus_component(spec)
            .map_err(mimop_core::board_io::InputError::InvalidArgument)
    }

    fn i2c_transfer(
        &mut self,
        x: mimop_core::board_io::I2cTransfer,
    ) -> Result<(), mimop_core::board_io::InputError> {
        let hz = mimop_core::board::BoardSystem::sys_clk_hz(self) as u32;
        self.system
            .periph
            .i2c_bus
            .input(self.system.current_tick.0, hz, x)
    }
    fn take_i2c_result(&mut self) -> Option<mimop_core::board_io::I2cResult> {
        self.system.periph.i2c_bus.result()
    }

    fn usb(&mut self) -> Option<&mut dyn mimop_core::usb::UsbHost> {
        Some(&mut self.system)
    }
    fn fault_capabilities(&self) -> mimop_core::fault::FaultCapabilities {
        use mimop_core::fault::UartLineError::{Break, Framing, Parity};
        mimop_core::fault::FaultCapabilities {
            registers: self.system.fault_register_capabilities(),
            flash: vec![mimop_core::fault::MemRegion {
                name: "FLASH".into(),
                base: 0x1000_0000,
                len: self.system.bus.xip().size() as u64,
            }],
            sram: vec![mimop_core::fault::MemRegion {
                name: "SRAM".into(),
                base: Rp2350System::SRAM_FAULT_BASE,
                len: Rp2350System::SRAM_FAULT_LEN,
            }],
            uart_rx_errors: vec![
                (0, vec![Framing, Parity, Break]),
                (1, vec![Framing, Parity, Break]),
            ],
            watchdog_reset: true,
            dma_channels: 16,
        }
    }
    fn inject_fault(
        &mut self,
        fault: &mimop_core::fault::Fault,
    ) -> Result<(), mimop_core::board_io::InputError> {
        match fault {
            mimop_core::fault::Fault::RegXor { core, reg, xor } => {
                self.system.inject_reg_xor(*core, reg, *xor)
            }
            mimop_core::fault::Fault::FlashXor { addr, xor } => {
                self.system.inject_flash_xor(*addr, *xor)
            }
            mimop_core::fault::Fault::SramXor { addr, xor } => {
                self.system.inject_sram_xor(*addr, *xor)
            }
            mimop_core::fault::Fault::WatchdogReset => {
                self.system.inject_watchdog_reset();
                Ok(())
            }
            mimop_core::fault::Fault::DmaBusError { channel, kind } => {
                self.system.dma.inject_bus_error(*channel, *kind)
            }
            _ => Err(mimop_core::board_io::InputError::Unsupported(
                fault.kind_name().into(),
            )),
        }
    }

    fn input_capabilities(&self) -> mimop_core::board_io::InputCapabilities {
        mimop_core::board_io::InputCapabilities {
            gpio_drive_mask: HOST_DRIVE_MASK,
            buttons: Vec::new(),
            adc_channels: 0b1111,
            paced_uart_ports: 0b11,
            ethernet: false,
            usb: true,
            reset: false,
        }
    }
    fn drive_gpio(
        &mut self,
        pin: u8,
        level: Option<bool>,
    ) -> Result<(), mimop_core::board_io::InputError> {
        if pin >= 64 || HOST_DRIVE_MASK & (1u64 << pin) == 0 {
            return Err(mimop_core::board_io::InputError::InvalidArgument(format!(
                "GPIO {pin}"
            )));
        }
        let bit = 1u64 << pin;
        match level {
            Some(high) => {
                self.host_drive.drive |= bit;
                if high {
                    self.host_drive.level |= bit;
                } else {
                    self.host_drive.level &= !bit;
                }
            }
            None => {
                self.host_drive.drive &= !bit;
                self.host_drive.level &= !bit;
            }
        }
        self.system
            .set_gpio_drive(self.host_drive.drive, self.host_drive.level);
        Ok(())
    }
    fn set_adc_voltage(
        &mut self,
        channel: u8,
        volts: f64,
    ) -> Result<(), mimop_core::board_io::InputError> {
        if channel >= 4 || !volts.is_finite() || volts < 0.0 || volts > u32::MAX as f64 / 1000.0 {
            return Err(mimop_core::board_io::InputError::InvalidArgument(format!(
                "ADC {channel} voltage {volts}"
            )));
        }
        let mv = (volts * 1000.0 + 0.5) as u32;
        self.system.periph.set_adc_channel_mv(channel as usize, mv);
        self.host_adc[channel as usize] = Some(mv);
        Ok(())
    }
}

impl mimop_core::board_io::BoardSignals for Pico2System {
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
        // slice resolves both lo (GPIO0-31) and hi (GPIO32-47) banks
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
    fn framebuffer(&self) -> Option<mimop_core::board_io::Framebuffer<'_>> {
        self.system.periph.spi_bus.framebuffer()
    }
    fn bus_components(&self) -> Vec<mimop_core::bus_component::BusComponentInfo> {
        self.system
            .periph
            .i2c_bus
            .component_info(&self.system.periph.spi_bus)
    }

    fn gpio_pad_levels(&self) -> Option<u64> {
        let lo = &self.system.resolved_gpio;
        let hi = &self.system.resolved_gpio_hi;
        Some(
            u64::from((lo.out() & lo.oe()) | (lo.input() & !lo.oe()))
                | (u64::from(((hi.out() & hi.oe()) | (hi.input() & !hi.oe())) & 0xffff) << 32),
        )
    }
    fn external_gpio_drive(&self) -> mimop_core::board_io::GpioDrive {
        self.host_drive
    }
    fn host_adc_millivolts(&self, channel: u8) -> Option<u32> {
        self.host_adc.get(channel as usize).copied().flatten()
    }
    fn uart_tx_line_config(&self, port: u8) -> Option<mimop_core::board_io::UartLineConfig> {
        match port {
            0 => self.system.periph.uart0.tx_line_config(),
            1 => self.system.periph.uart1.tx_line_config(),
            _ => None,
        }
    }
    fn uart_rx_line_config(&self, port: u8) -> Option<mimop_core::board_io::UartLineConfig> {
        match port {
            0 => self.system.periph.uart0.rx_line_config(),
            1 => self.system.periph.uart1.rx_line_config(),
            _ => None,
        }
    }
    fn pin_by_name(&self, name: &str) -> Option<u8> {
        mimop_core::board_io::default_pin_by_name(name).filter(|pin| *pin < 30)
    }
}

#[cfg(test)]
mod board_io_detail_tests {
    use super::*;
    use mimop_core::board::BoardSystem;
    use mimop_core::board_io::{BoardInput, BoardSignals, InputError, UartParity};

    #[test]
    fn firmware_samples_host_input_on_next_instruction() {
        let mut board = Pico2System::new();
        let pc = 0x2000_0000;
        // RP2350 §9.7: enable GPIO2 input and release pad isolation first.
        let code = [0x601au16, 0x4801, 0x6801, 0xe7fe];
        for (i, instruction) in code.iter().enumerate() {
            board
                .soc_mut()
                .bus
                .sram_mut()
                .load(pc + (i as u32) * 2, &instruction.to_le_bytes());
        }
        board
            .soc_mut()
            .bus
            .sram_mut()
            .load(pc + 8, &0xD000_0004u32.to_le_bytes());
        let mimop_rp2350::system::CpuCore::Arm(core) = &mut board.soc_mut().core0 else {
            unreachable!()
        };
        core.reg.set_pc(pc);
        core.reg.set_sp_main(0x2008_0000);
        core.reg.r[2] = 0x56;
        core.reg.r[3] = 0x4003_800c;
        BoardSystem::step_one(&mut board);
        board.drive_gpio(2, Some(true)).unwrap();
        BoardSystem::step_one(&mut board);
        BoardSystem::step_one(&mut board);
        let mimop_rp2350::system::CpuCore::Arm(core) = &board.soc().core0 else {
            unreachable!()
        };
        assert_ne!(core.reg.r[1] & 4, 0);
    }

    #[test]
    fn drive_survives_firmware_reload() {
        let mut board = Pico2System::new();
        board.drive_gpio(2, Some(true)).unwrap();
        let _ = BoardSystem::load_elf(&mut board, &[]);
        assert_eq!(board.external_gpio_drive().level & 4, 4);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
    }

    #[test]
    fn uart_line_config_uses_programmed_registers_and_rx_override() {
        let mut board = Pico2System::new();
        assert_eq!(board.uart_tx_line_config(0), None);
        board.soc_mut().periph.uart0.write(0x024, 26);
        board.soc_mut().periph.uart0.write(0x028, 3);
        board.soc_mut().periph.uart0.write(0x02c, 3 << 5);
        let tx = board.uart_tx_line_config(0).unwrap();
        assert_eq!(
            (tx.data_bits, tx.parity, tx.stop_bits),
            (8, UartParity::None, 1)
        );
        BoardInput::set_uart_rx_baud_override(&mut board, 0, Some(9600));
        let rx = board.uart_rx_line_config(0).unwrap();
        assert_eq!(rx.bit_ticks_den, 9600);
        assert_eq!(rx.bit_ticks_num, BoardSystem::sys_clk_hz(&board));
    }
    #[test]
    fn host_adc_shadow_survives_reload_and_rejects_invalid_input() {
        let mut board = Pico2System::new();
        assert_eq!(board.input_capabilities().adc_channels, 0b1111);
        assert_eq!(board.host_adc_millivolts(0), None);
        board.set_adc_voltage(0, 1.650).unwrap();
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        for volts in [f64::NAN, -1.0, u32::MAX as f64 / 1000.0 + 1.0] {
            assert!(matches!(
                board.set_adc_voltage(0, volts),
                Err(InputError::InvalidArgument(_))
            ));
        }
        assert!(matches!(
            board.set_adc_voltage(4, 1.0),
            Err(InputError::InvalidArgument(_))
        ));
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        let _ = BoardSystem::load_elf(&mut board, &[]);
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        board.soc_mut().periph.adc_mut().write(Tick(0), 0, 1 | 4);
        board.soc_mut().periph.adc_mut().step(Tick(300));
        assert_eq!(
            board.soc_mut().periph.adc().debug_read(4),
            1650 * 4095 / 3300
        );
    }

    #[test]
    fn adc_voltage_validation_and_half_up_conversion() {
        let mut board = Pico2System::new();
        board.set_adc_voltage(0, 1.2345).unwrap();
        assert_eq!(board.host_adc_millivolts(0), Some(1235));
        board.soc_mut().periph.adc_mut().write(Tick(0), 0, 1 | 4);
        board.soc_mut().periph.adc_mut().step(Tick(300));
        assert_eq!(
            board.soc_mut().periph.adc().debug_read(4),
            1235 * 4095 / 3300
        );
    }

    #[test]
    fn buttons_are_not_advertised() {
        let mut board = Pico2System::new();
        assert!(board.input_capabilities().buttons.is_empty());
        assert!(matches!(
            board.set_button("bootsel", true),
            Err(InputError::Unsupported(_))
        ));
    }
}

impl mimop_core::rtt_poller::RttMemory for Pico2System {
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        mimop_core::rtt_poller::RttMemory::read_memory(self.soc(), addr, buf)
    }
    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
        mimop_core::rtt_poller::RttMemory::write_memory(self.soc_mut(), addr, data)
    }
}
impl mimop_core::semihosting::SemihostTarget for Pico2System {
    fn semihost_pending(&self) -> Option<mimop_core::debug::CoreId> {
        mimop_core::semihosting::SemihostTarget::semihost_pending(self.soc())
    }
    fn semihost_args(&self, core: mimop_core::debug::CoreId) -> (u32, u32) {
        mimop_core::semihosting::SemihostTarget::semihost_args(self.soc(), core)
    }
    fn semihost_complete(&mut self, core: mimop_core::debug::CoreId, r0: u32) {
        mimop_core::semihosting::SemihostTarget::semihost_complete(self.soc_mut(), core, r0);
    }
}

#[cfg(test)]
mod semihosting_tests {
    use super::*;
    use mimop_core::{
        board::BoardSystem,
        semihosting::{Semihost, SemihostStop, run_semihosting_until},
    };
    #[test]
    fn board_driver_steps_then_intercepts() {
        let mut board = Pico2System::new();
        let pc = 0x2000_0100;
        mimop_core::rtt_poller::RttMemory::write_memory(
            board.soc_mut(),
            pc,
            &[0x00, 0xbf, 0xab, 0xbe],
        );
        let mimop_rp2350::system::CpuCore::Arm(cpu) = &mut board.soc_mut().core0 else {
            panic!("ARM expected")
        };
        cpu.reg.set_pc(pc);
        cpu.reg.r[0] = 0x10;
        let mut host = Semihost::new("", 125_000_000, 0);
        assert_eq!(
            run_semihosting_until(&mut board, &mut host, Tick(5)),
            SemihostStop::Call(0)
        );
        assert_eq!(board.current_tick(), Tick(1));
    }
}

#[cfg(test)]
mod incremental_mmio_warning_tests {
    use super::*;
    use mimop_core::board::{BoardSystem, MmioPolicy};
    use mimop_rp2350::system::CpuCore;

    #[test]
    fn board_warning_count_and_slice_match_full_list() {
        let mut board = Pico2System::new();
        board.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        board
            .system
            .bus
            .sram_mut()
            .load(0x2000_0000, &0x6008u16.to_le_bytes());
        if let CpuCore::Arm(cpu) = &mut board.system.core0 {
            cpu.set_pc(0x2000_0000);
            cpu.reg.r[1] = 0x4016_0000;
        }
        board.step_one();
        let all = board.lenient_mmio_warnings();
        assert_eq!(all.len(), 1);
        assert_eq!(board.lenient_mmio_warning_count(), all.len());
        assert_eq!(board.lenient_mmio_warnings_from(0), all);
        assert!(board.lenient_mmio_warnings_from(2).is_empty());
    }
}
