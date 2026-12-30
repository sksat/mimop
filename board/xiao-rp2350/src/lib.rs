//! Seeeduino XIAO RP2350 board profile for the mimop RP2350 emulator.
//!
//! Thin board wrapper around `Rp2350System` with XIAO-specific fixed wiring:
//! a single yellow user LED on GP25 (active-low, like every XIAO), an onboard
//! WS2812 "NeoPixel" on GP22 with its power switch on GP23, and the 14-pin
//! XIAO header (D0-D10 + 3V3 / GND / 5V).
//!
//! Pin data follows the Seeed Studio XIAO RP2350 pinout (cross-checked against
//! the TinyGo and NuttX board definitions): D0-D2 are the only analog-capable
//! pins (GPIO26-28 → ADC0-2), and D3 is GPIO5 — this is where the XIAO RP2350
//! diverges from the XIAO RP2040, whose D3 is GPIO29/ADC3.

pub mod state;

pub use mimop_core::time::Tick;
pub use mimop_rp2350 as rp2350;

use mimop_core::board::{
    BoardControl, BoardMeta, BoardSystem, GpioSnapshot, LedStates, LoadResult, PinFunction,
    PinMapping, UartRxAccept,
};
use mimop_rp2350::system::{ArchSel, Rp2350System};

/// User LED (yellow) — GP25, **active-low** (LOW = lit), same convention as
/// the rest of the XIAO family.
const LED_USER_GPIO: u8 = 25;
/// Onboard WS2812 (NeoPixel) data line.
const NEOPIXEL_DATA_GPIO: u8 = 22;
/// Onboard WS2812 power switch (active-high).
const NEOPIXEL_POWER_GPIO: u8 = 23;
const HOST_DRIVE_MASK: u64 = (1u64 << 30) - 1;

/// Board identity, flash size, and 14-pin header map for the Seeeduino XIAO RP2350.
pub struct XiaoRp2350Meta;

impl BoardMeta for XiaoRp2350Meta {
    const NAME: &'static str = "Seeeduino XIAO RP2350";
    const FLASH_SIZE: usize = 2 * 1024 * 1024; // 2MB

    /// XIAO RP2350 14-pin header mapping. Physical pins 1-14: D0-D10 (GPIO),
    /// then 3V3, GND, 5V — the same physical layout as the XIAO RP2040, but
    /// with an RP2350-specific GPIO assignment for D3 (GPIO5, no ADC).
    ///
    /// Onboard-only nets (GP25 user LED, GP22/GP23 WS2812) are deliberately
    /// absent: this map describes what a user can wire to.
    const PIN_MAP: &'static [PinMapping] = &[
        PinMapping {
            physical_pin: 1,
            function: PinFunction::GpioAdc(26, 0),
        }, // D0/A0
        PinMapping {
            physical_pin: 2,
            function: PinFunction::GpioAdc(27, 1),
        }, // D1/A1
        PinMapping {
            physical_pin: 3,
            function: PinFunction::GpioAdc(28, 2),
        }, // D2/A2
        PinMapping {
            physical_pin: 4,
            function: PinFunction::Gpio(5),
        }, // D3 (digital only — RP2350 ADC is GPIO26-29)
        PinMapping {
            physical_pin: 5,
            function: PinFunction::Gpio(6),
        }, // D4/SDA
        PinMapping {
            physical_pin: 6,
            function: PinFunction::Gpio(7),
        }, // D5/SCL
        PinMapping {
            physical_pin: 7,
            function: PinFunction::Gpio(0),
        }, // D6/TX
        PinMapping {
            physical_pin: 8,
            function: PinFunction::Gpio(1),
        }, // D7/RX
        PinMapping {
            physical_pin: 9,
            function: PinFunction::Gpio(2),
        }, // D8/SCK
        PinMapping {
            physical_pin: 10,
            function: PinFunction::Gpio(4),
        }, // D9/MISO
        PinMapping {
            physical_pin: 11,
            function: PinFunction::Gpio(3),
        }, // D10/MOSI
        PinMapping {
            physical_pin: 12,
            function: PinFunction::Power3v3,
        },
        PinMapping {
            physical_pin: 13,
            function: PinFunction::Gnd,
        },
        PinMapping {
            physical_pin: 14,
            function: PinFunction::Vbus,
        }, // 5V (USB VBUS)
    ];
}

/// Seeeduino XIAO RP2350 board system.
///
/// Delegates execution to `Rp2350System` (same SoC wrapper as the Pico 2) and
/// adds the XIAO-specific observation surface.
pub struct XiaoRp2350System {
    pub system: Rp2350System,
    host_drive: mimop_core::board_io::GpioDrive,
    host_adc: [Option<u32>; 3],
    firmware_fingerprint: Option<[u8; 32]>,
}

/// Default XIAO RP2350 silicon: RP2350A QFN60, stepping A4.
/// Both boards use RP2350A (RP2350B is QFN80). RP2350 datasheet Appendix C
/// lists A4 ROM and CHIP_ID revision 3; 2024 launch units shipped A2 and can
/// be selected with `--revision a2`. Vendors do not publish per-unit stepping.
pub const DEFAULT_VARIANT: mimop_rp_common::errata::ChipVariant =
    mimop_rp_common::errata::ChipVariant::rp2350_default();

impl XiaoRp2350System {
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
            host_adc: [None; 3],
            firmware_fingerprint: None,
        }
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
            host_adc: [None; 3],
        }
    }

    /// User LED (GP25) state. Active-low: lit when the pin is output-enabled
    /// and driven LOW. A floating (not output-enabled) pin reads as OFF.
    pub fn led_user_on(&self) -> bool {
        let gpio = &self.system.resolved_gpio;
        gpio.pin_oe(LED_USER_GPIO) && !gpio.pin_out(LED_USER_GPIO)
    }

    /// WS2812 power switch (GP23) state. Active-high.
    pub fn neopixel_power_on(&self) -> bool {
        self.system
            .resolved_gpio
            .is_output_high(NEOPIXEL_POWER_GPIO)
    }

    /// WS2812 data line (GP22) level. The serial pixel protocol itself is not
    /// decoded — this is raw line observation, same as the XIAO RP2040.
    pub fn neopixel_data_high(&self) -> bool {
        self.system.resolved_gpio.is_output_high(NEOPIXEL_DATA_GPIO)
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
        150_000_000
    }

    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.system.periph.uart0.drain_tx(),
            1 => self.system.periph.uart1.drain_tx(),
            _ => Vec::new(),
        }
    }

    fn led_states(&self) -> LedStates {
        // Only the yellow user LED on GP25 (active-low) is directly observable.
        // The onboard WS2812 is a serial pixel on GP22, not three on/off
        // channels; it is exposed via `neopixel_power_on` / `neopixel_data_high`.
        LedStates::Single {
            on: self.led_user_on(),
        }
    }

    fn gpio_output_state(&self) -> GpioSnapshot {
        // Route through the SoC's resolved lo/hi GPIO banks — same wiring as
        // Pico 2 (both wrap `Rp2350System`). Hi bank bit `i` is placed at u64
        // bit `32 + i` so consumers can slice `output & (1 << gpio)` uniformly.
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
        // Without the `mimop-rp2350/profile` feature all fields are zero;
        // with it they reflect live activity on the step_one hot path.
        self.system.profile.to_json()
    }

    fn dma_snapshot_json(&self) -> String {
        mimop_rp2350::snapshot::dma_snapshot_json(&self.system)
    }

    fn pio_snapshot_json(&self) -> String {
        mimop_rp2350::snapshot::pio_snapshot_json(&self.system)
    }

    fn board_name(&self) -> &'static str {
        // Must match the selector string in WebSystem::create.
        "xiao-rp2350"
    }

    fn snapshot_capabilities_json(&self) -> String {
        // Same RP2350 peripheral shape as Pico 2; the Web UI sizes its DMA
        // and PIO tabs from these counts without hard-coding board names.
        r#"{"dma_channels":16,"pio_blocks":3,"pio_sms_per_block":4}"#.to_string()
    }

    fn cpu_registers(&self) -> Box<dyn mimop_core::board::Registers> {
        self.system.cpu_registers()
    }

    fn read_memory(&self, addr: u64, width: mimop_core::assert_dsl::MemWidth) -> Option<u64> {
        self.system.read_memory_u64(addr, width)
    }

    fn rtt_capability(&mut self) -> Option<mimop_core::rtt_poller::RttCapability<'_>> {
        // Same wiring as the Pico 2: window and accessor are advertised
        // together so neither half can go missing on its own.
        Some(mimop_core::rtt_poller::RttCapability {
            scan_range: mimop_core::rtt_poller::RttScanRange::rp2350(),
            memory: &mut self.system,
        })
    }
}

impl BoardControl for XiaoRp2350System {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_reset_preserves_variant_and_override() {
        use mimop_rp_common::errata::{
            ChipVariant, ErrataConfig, Override, Package, Rp2350Stepping, Stepping,
        };
        let variant =
            ChipVariant::new(Stepping::Rp2350(Rp2350Stepping::A2), Package::Qfn60).unwrap();
        let mut board = XiaoRp2350System::with_errata(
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
        // Regression: `gpio_output_state()` once hard-coded 0; it must mirror
        // the SoC's resolved GPIO state on both banks.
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
        use mimop_core::board::{BoardSystem, RegValue};
        let mut sys = XiaoRp2350System::new();
        if let mimop_rp2350::system::CpuCore::Arm(state) = &mut sys.system.core0 {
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
    fn rtt_capability_is_wired_for_xiao_rp2350() {
        // Both RP2350 boards must surface RttMemory via the shared SoC impl;
        // round-trip a tag through SRAM to prove the path. The SRAM window
        // rides along in the same value, so the two halves cannot drift apart.
        use mimop_core::board::BoardSystem;
        use mimop_core::rtt_poller::RttScanRange;
        let mut sys = XiaoRp2350System::new();
        let cap = sys
            .rtt_capability()
            .expect("XIAO RP2350 must surface an RTT capability");
        assert_eq!(
            cap.scan_range,
            RttScanRange::rp2350(),
            "XIAO RP2350 must advertise the same 520 KB window as the Pico 2"
        );
        let addr = 0x2000_3000u32;
        assert_eq!(cap.memory.write_memory(addr, b"xiao"), 4);
        let mut buf = [0u8; 4];
        assert_eq!(cap.memory.read_memory(addr, &mut buf), 4);
        assert_eq!(&buf, b"xiao");
    }

    #[test]
    fn profile_json_includes_total_steps_field() {
        use mimop_core::board::BoardSystem;
        let sys = XiaoRp2350System::new();
        let json = sys.profile_json();
        assert_ne!(json, "{}", "UI-4: stop returning empty dict");
        assert!(json.contains("total_steps"));
    }

    #[test]
    fn snapshot_all_json_reports_xiao_rp2350_board() {
        use mimop_core::board::BoardSystem;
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

    /// GPIO count of the RP2350A (QFN-60) — the package the XIAO RP2350
    /// carries, and the real upper bound on its header pins.
    ///
    /// Deliberately not 48. That is the RP2350B (QFN-80), and it is also what
    /// `Rp2350System` models, because the SoC crate backs both packages. So a
    /// header pin mistakenly claiming GPIO30-47 would still resolve to a live
    /// register and behave plausibly at runtime — `PIN_MAP` is the only place
    /// the package boundary is written down, which is what makes checking it
    /// here worth doing.
    const RP2350A_GPIO_COUNT: u8 = 30;

    /// GPIO numbers in `gpios` that a bank of `bank_size` pins cannot bond out.
    fn gpios_outside_bank(gpios: &[u8], bank_size: u8) -> Vec<u8> {
        gpios.iter().copied().filter(|&n| n >= bank_size).collect()
    }

    #[test]
    fn bank_check_rejects_gpios_only_the_rp2350b_bonds_out() {
        // WF-A boundary case. `pin_map_maps_all_digital_pins` used to bound
        // the header GPIOs by `< 48`, which is the RP2350B's bank, so every
        // GPIO the wider package exposes was accepted on a 30-pin part and a
        // D-pin typo'd into GPIO30-47 sailed through. Pin the edge itself:
        // 29 is the last real RP2350A GPIO, 30 is the first one that is not.
        assert!(gpios_outside_bank(&[0, 29], RP2350A_GPIO_COUNT).is_empty());
        assert_eq!(gpios_outside_bank(&[30], RP2350A_GPIO_COUNT), vec![30]);
        assert_eq!(
            gpios_outside_bank(&[29, 30, 47, 48], RP2350A_GPIO_COUNT),
            vec![30, 47, 48]
        );

        // And confirm the old bound was the hole, not a stricter check that
        // happened to be written oddly: under `< 48` those same pins pass.
        assert!(gpios_outside_bank(&[30, 47], 48).is_empty());
    }

    #[test]
    fn user_led_default_off() {
        // At reset GPIO25 is not output-enabled, so the active-low user LED
        // reads OFF (an un-driven pin must never look lit).
        let sys = XiaoRp2350System::new();
        assert_eq!(sys.led_states(), LedStates::Single { on: false });
    }

    #[test]
    fn led_states_reflects_gpio25_active_low() {
        let mut sys = XiaoRp2350System::new();
        // Output-enabled and driven LOW → LED ON (active-low).
        sys.system.resolved_gpio.set_oe(1 << 25);
        sys.system.resolved_gpio.set_out(0);
        assert_eq!(sys.led_states(), LedStates::Single { on: true });
        assert!(sys.led_user_on());

        // Driven HIGH → LED OFF.
        sys.system.resolved_gpio.set_out(1 << 25);
        assert_eq!(sys.led_states(), LedStates::Single { on: false });

        // Not output-enabled (input / Hi-Z) → OFF regardless of OUT.
        sys.system.resolved_gpio.set_oe(0);
        sys.system.resolved_gpio.set_out(0);
        assert_eq!(sys.led_states(), LedStates::Single { on: false });
    }

    #[test]
    fn neopixel_power_and_data_observation() {
        let mut sys = XiaoRp2350System::new();
        assert!(!sys.neopixel_power_on());
        assert!(!sys.neopixel_data_high());
        // GP23 = NeoPixel power (active-high), GP22 = WS2812 data line.
        sys.system.resolved_gpio.set_oe((1 << 23) | (1 << 22));
        sys.system.resolved_gpio.set_out((1 << 23) | (1 << 22));
        assert!(sys.neopixel_power_on());
        assert!(sys.neopixel_data_high());
    }

    #[test]
    fn pin_map_maps_all_digital_pins() {
        use mimop_core::board::{BoardMeta, PinFunction};

        // 14-pin XIAO header: D0-D10 + 3V3 + GND + 5V.
        assert_eq!(XiaoRp2350Meta::PIN_MAP.len(), 14);
        assert_eq!(XiaoRp2350Meta::NAME, "Seeeduino XIAO RP2350");

        // Physical pins are 1..=14, contiguous and in order.
        let physical: Vec<u8> = XiaoRp2350Meta::PIN_MAP
            .iter()
            .map(|p| p.physical_pin)
            .collect();
        assert_eq!(physical, (1..=14).collect::<Vec<u8>>());

        // D0..D10 GPIO numbers, per the Seeed XIAO RP2350 pinout.
        let gpios: Vec<u8> = XiaoRp2350Meta::PIN_MAP
            .iter()
            .filter_map(|p| match p.function {
                PinFunction::Gpio(n) | PinFunction::GpioAdc(n, _) => Some(n),
                _ => None,
            })
            .collect();
        assert_eq!(gpios, vec![26, 27, 28, 5, 6, 7, 0, 1, 2, 4, 3]);

        // Every GPIO number is inside the RP2350A bank and appears once.
        let mut sorted = gpios.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), gpios.len(), "duplicate GPIO in PIN_MAP");
        assert_eq!(
            gpios_outside_bank(&gpios, RP2350A_GPIO_COUNT),
            Vec::<u8>::new(),
            "header GPIO outside the RP2350A bank (0-{})",
            RP2350A_GPIO_COUNT - 1
        );

        // Only D0/D1/D2 are analog-capable (Seeed: "19 GPIOs, 3 analog").
        let adc: Vec<(u8, u8)> = XiaoRp2350Meta::PIN_MAP
            .iter()
            .filter_map(|p| match p.function {
                PinFunction::GpioAdc(gpio, ch) => Some((gpio, ch)),
                _ => None,
            })
            .collect();
        assert_eq!(adc, vec![(26, 0), (27, 1), (28, 2)]);

        // Power rails on the last three physical pins.
        assert!(matches!(
            XiaoRp2350Meta::PIN_MAP[11].function,
            PinFunction::Power3v3
        ));
        assert!(matches!(
            XiaoRp2350Meta::PIN_MAP[12].function,
            PinFunction::Gnd
        ));
        assert!(matches!(
            XiaoRp2350Meta::PIN_MAP[13].function,
            PinFunction::Vbus
        ));
    }

    #[test]
    fn pin_map_does_not_expose_onboard_led_pins() {
        // GP25 (user LED), GP22/GP23 (WS2812 data/power) are board-internal
        // and must not be published as header pins.
        use mimop_core::board::{BoardMeta, PinFunction};
        for pin in XiaoRp2350Meta::PIN_MAP {
            if let PinFunction::Gpio(n) | PinFunction::GpioAdc(n, _) = pin.function {
                assert!(
                    !matches!(n, 22 | 23 | 25),
                    "onboard-only GPIO{n} leaked into the header map"
                );
            }
        }
    }

    #[test]
    fn read_memory_reads_sram() {
        use mimop_core::assert_dsl::MemWidth;
        let mut sys = XiaoRp2350System::new();
        // Seed SRAM through the RTT memory accessor (same SoC memory).
        let addr = 0x2000_1000u32;
        sys.rtt_capability()
            .unwrap()
            .memory
            .write_memory(addr, &0xDEAD_BEEFu32.to_le_bytes());

        assert_eq!(
            sys.read_memory(u64::from(addr), MemWidth::U32),
            Some(0xDEAD_BEEF)
        );
        assert_eq!(sys.read_memory(u64::from(addr), MemWidth::U8), Some(0xEF));
        // Unmapped address stays `None` rather than reading as zero.
        assert_eq!(sys.read_memory(0x0100_0000, MemWidth::U32), None);
    }

    #[test]
    fn load_elf_preserves_arch_selection() {
        use mimop_rp2350::system::{Arch, CpuCore};
        let mut sys = XiaoRp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::Arm,
        });
        // Invalid ELF: the load fails, but the reset path must keep ArchSel.
        let _ = sys.load_elf(&[]);
        assert!(matches!(sys.system.core0, CpuCore::RiscV(_)));
        assert!(matches!(sys.system.core1, CpuCore::Arm(_)));
    }

    #[test]
    fn push_uart_rx_routes_to_the_selected_port() {
        let mut sys = XiaoRp2350System::new();
        sys.push_uart_rx(0, b'A');
        assert!(sys.system.periph.uart0.rx_available());
        assert!(!sys.system.periph.uart1.rx_available());

        sys.push_uart_rx(1, b'B');
        assert!(sys.system.periph.uart1.rx_available());

        // Out-of-range index is a no-op on both directions.
        sys.push_uart_rx(7, b'C');
        assert!(sys.drain_uart_tx(7).is_empty());
    }

    #[test]
    fn load_elf_rejects_garbage_with_an_error() {
        let mut sys = XiaoRp2350System::new();
        let err = sys
            .load_elf(b"not an elf")
            .expect_err("must reject garbage");
        assert!(!err.is_empty());
        // Must delegate to Rp2350System, not return the skeleton's stub error.
        assert!(
            !err.contains("not yet implemented"),
            "load_elf must delegate to Rp2350System, got: {err}"
        );
    }

    #[test]
    fn fault_policy_is_selectable_and_survives_load_elf() {
        use mimop_core::board::{BoardSystem, FaultPolicy};
        let mut sys = XiaoRp2350System::new();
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
        let mut sys = XiaoRp2350System::new();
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
        let mut sys = XiaoRp2350System::new();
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
            let board = XiaoRp2350System::with_arch(arch);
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
        let mut board = XiaoRp2350System::new();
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
        let board = XiaoRp2350System::new();
        assert_eq!(board.pin_by_name("GP2"), Some(2));
        assert_eq!(board.pin_label(2), "gpio2");
        assert_eq!(board.input_capabilities().paced_uart_ports, 3);
        assert_eq!(board.uart_tx_line_config(7), None);
    }
}

impl mimop_core::board_io::BoardInput for XiaoRp2350System {
    fn framebuffer(&self) -> Option<mimop_core::board_io::Framebuffer<'_>> {
        self.system.periph.spi_bus.framebuffer()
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
            .spi_bus
            .attach(spec)
            .map_err(mimop_core::board_io::InputError::InvalidArgument)
    }
    fn bus_components(&self) -> Vec<mimop_core::bus_component::BusComponentInfo> {
        self.system.periph.spi_bus.info()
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
            adc_channels: 0b111,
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
        if channel >= 3 || !volts.is_finite() || volts < 0.0 || volts > u32::MAX as f64 / 1000.0 {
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

impl mimop_core::board_io::BoardSignals for XiaoRp2350System {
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
        if let Some(pin) = mimop_core::board_io::default_pin_by_name(name) {
            return (pin < 30).then_some(pin);
        }
        let n = name.trim().to_ascii_lowercase();
        let index = n
            .strip_prefix('d')
            .and_then(|n| n.parse::<usize>().ok())
            .filter(|i| *i < 11)
            .or_else(|| {
                n.strip_prefix('a')
                    .and_then(|n| n.parse::<usize>().ok())
                    .filter(|i| *i < 4)
            })?;
        match XiaoRp2350Meta::PIN_MAP[index].function {
            PinFunction::Gpio(pin) | PinFunction::GpioAdc(pin, _) => Some(pin),
            _ => None,
        }
    }
}

#[cfg(test)]
mod board_io_detail_tests {
    use super::*;
    use mimop_core::board::{BoardControl, BoardSystem};
    use mimop_core::board_io::{BoardInput, BoardSignals, InputError, UartParity};

    #[test]
    fn drive_survives_firmware_reload() {
        let mut board = XiaoRp2350System::new();
        board.drive_gpio(2, Some(true)).unwrap();
        let _ = BoardSystem::load_elf(&mut board, &[]);
        assert_eq!(board.external_gpio_drive().level & 4, 4);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
    }

    #[test]
    fn uart_line_config_uses_programmed_registers_and_rx_override() {
        let mut board = XiaoRp2350System::new();
        assert_eq!(board.uart_tx_line_config(0), None);
        board.soc_mut().periph.uart0.write(0x024, 26);
        board.soc_mut().periph.uart0.write(0x028, 3);
        board.soc_mut().periph.uart0.write(0x02c, 3 << 5);
        let tx = board.uart_tx_line_config(0).unwrap();
        assert_eq!(
            (tx.data_bits, tx.parity, tx.stop_bits),
            (8, UartParity::None, 1)
        );
        BoardControl::set_uart_rx_baud_override(&mut board, 0, Some(9600));
        let rx = board.uart_rx_line_config(0).unwrap();
        assert_eq!(rx.bit_ticks_den, 9600);
        assert_eq!(rx.bit_ticks_num, BoardSystem::sys_clk_hz(&board));
    }
    #[test]
    fn header_aliases_follow_pin_map() {
        let board = XiaoRp2350System::new();
        assert_eq!(board.pin_by_name("D3"), Some(5));
        assert_eq!(board.pin_by_name("A0"), Some(26));
        assert_eq!(board.pin_by_name("D10"), Some(3));
        assert_eq!(board.pin_by_name("D11"), None);
    }
    #[test]
    fn host_adc_shadow_survives_reload_and_rejects_invalid_input() {
        let mut board = XiaoRp2350System::new();
        assert_eq!(board.input_capabilities().adc_channels, 0b111);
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
            board.set_adc_voltage(3, 1.0),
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
        let mut board = XiaoRp2350System::new();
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
        let mut board = XiaoRp2350System::new();
        assert!(board.input_capabilities().buttons.is_empty());
        assert!(matches!(
            board.set_button("bootsel", true),
            Err(InputError::Unsupported(_))
        ));
    }
}

impl mimop_core::rtt_poller::RttMemory for XiaoRp2350System {
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        mimop_core::rtt_poller::RttMemory::read_memory(self.soc(), addr, buf)
    }
    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
        mimop_core::rtt_poller::RttMemory::write_memory(self.soc_mut(), addr, data)
    }
}
impl mimop_core::semihosting::SemihostTarget for XiaoRp2350System {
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
        let mut board = XiaoRp2350System::new();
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
