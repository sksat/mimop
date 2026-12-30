//! Arduino UNO board profile for the mimop ATmega328P emulator.
//!
//! This crate provides `ArduinoUnoSystem`, a board-level wrapper around
//! `Atmega328pSystem` with UNO-specific fixed wiring: LED on D13 (PB5),
//! 16 MHz clock, and Arduino pin mapping.

pub mod state;

use mimop_atmega328p::system::Atmega328pSystem;
use mimop_core::board::{
    BoardControl, BoardSystem, GpioSnapshot, LedStates, LoadResult, MmioPolicy, UartRxAccept,
};
use mimop_core::time::Tick;

/// Arduino UNO D13 LED pin: PB5 = linear pin 5.
const LED_PIN: u8 = 5;

/// Board-level wrapper around [`Atmega328pSystem`] with UNO fixed wiring
/// (D13 LED on PB5). The 16 MHz clock is fixed by the SoC crate.
pub struct ArduinoUnoSystem {
    system: Atmega328pSystem,
    host_drive: mimop_core::board_io::GpioDrive,
    host_adc: [Option<u32>; 6],
    firmware_fingerprint: Option<[u8; 32]>,
    mmio_policy: MmioPolicy,
}

impl ArduinoUnoSystem {
    /// SHA-256 of the exact firmware image bytes passed to the loader.
    pub fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        self.firmware_fingerprint
    }

    /// Record the firmware image provenance used in a saved-state header.
    pub fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        self.firmware_fingerprint = fingerprint;
    }

    pub fn new() -> Self {
        let mut board = Self {
            system: Atmega328pSystem::new(),
            host_drive: mimop_core::board_io::GpioDrive::default(),
            host_adc: [None; 6],
            firmware_fingerprint: None,
            mmio_policy: MmioPolicy::Strict,
        };
        board.apply_host_drive();
        board
    }

    fn fresh_system(&mut self) {
        let fuses = self.system.flash_controller.fuses;
        self.system = Atmega328pSystem::new();
        self.system.flash_controller.fuses = fuses;
    }

    fn apply_host_drive(&mut self) {
        let gpio = &mut self.system.gpio;
        gpio.portb
            .set_host_input(self.host_drive.drive as u8, self.host_drive.level as u8);
        gpio.portc.set_host_input(
            (self.host_drive.drive >> 8) as u8,
            (self.host_drive.level >> 8) as u8,
        );
        gpio.portd.set_host_input(
            (self.host_drive.drive >> 15) as u8,
            (self.host_drive.level >> 15) as u8,
        );
    }

    /// LED on D13 (PB5): true if output-enabled and high.
    pub fn led_on(&self) -> bool {
        let gpio = &self.system.gpio;
        gpio.portb.ddr & (1 << LED_PIN) != 0 && gpio.portb.port() & (1 << LED_PIN) != 0
    }

    /// Read-only access to the underlying SoC system.
    pub fn soc(&self) -> &Atmega328pSystem {
        &self.system
    }

    /// Mutable access to the underlying SoC system.
    pub fn soc_mut(&mut self) -> &mut Atmega328pSystem {
        &mut self.system
    }
}

impl Default for ArduinoUnoSystem {
    fn default() -> Self {
        Self::new()
    }
}

impl BoardSystem for ArduinoUnoSystem {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        self.fresh_system();
        self.host_adc = [None; 6];
        self.apply_host_drive();
        let (segments_loaded, bytes_loaded) = self.system.load_elf(data)?;
        self.firmware_fingerprint = Some(mimop_core::state::firmware_fingerprint(data));
        Ok(LoadResult {
            segments_loaded,
            bytes_loaded,
            entry_point: self.system.cpu.pc * 2,
        })
    }

    fn step_one(&mut self) -> bool {
        self.system.step_one().is_some()
    }

    fn step_one_observed(
        &mut self,
        obs: &mut dyn mimop_core::exec_observe::ExecObserver,
    ) -> Result<bool, String> {
        Ok(self.system.step_one_observed(obs).is_some())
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

    fn current_tick(&self) -> Tick {
        self.system.current_tick
    }

    fn sys_clk_hz(&self) -> u64 {
        16_000_000 // 16 MHz
    }

    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.system.usart0.drain_tx(),
            _ => Vec::new(),
        }
    }

    fn led_states(&self) -> LedStates {
        LedStates::Single { on: self.led_on() }
    }

    fn gpio_output_state(&self) -> GpioSnapshot {
        GpioSnapshot::<u32> {
            output: self.system.gpio.output_bitmask(),
            output_enable: self.system.gpio.output_enable_bitmask(),
            pin_count: 23,
        }
        .into()
    }

    fn debug_summary(&self) -> String {
        self.system.debug_summary()
    }

    fn profile_json(&self) -> String {
        "{}".to_string()
    }

    fn board_name(&self) -> &'static str {
        // Must match the selector string in WebSystem::create.
        "arduino-uno"
    }

    fn cpu_registers(&self) -> Box<dyn mimop_core::board::Registers> {
        Box::new(self.system.cpu.clone())
    }

    fn read_memory(&self, addr: u64, width: mimop_core::assert_dsl::MemWidth) -> Option<u64> {
        self.system.read_memory_u64(addr, width)
    }

    /// Arduino UNO firmware ships as Intel HEX at least as often as ELF
    /// (avrdude convention). Auto-detect: HEX records start with `:`.
    fn load_firmware(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        if data.first() == Some(&b':') {
            self.fresh_system();
            self.host_adc = [None; 6];
            self.apply_host_drive();
            let bytes_loaded = load_ihex(&mut self.system, data)?;
            self.firmware_fingerprint = Some(mimop_core::state::firmware_fingerprint(data));
            Ok(LoadResult {
                segments_loaded: 1,
                bytes_loaded,
                entry_point: self.system.cpu.pc * 2,
            })
        } else {
            self.load_elf(data)
        }
    }

    fn set_mmio_policy(&mut self, policy: MmioPolicy) -> Result<(), String> {
        self.mmio_policy = policy;
        Ok(())
    }

    fn mmio_policy(&self) -> Option<MmioPolicy> {
        Some(self.mmio_policy)
    }
}

/// Load Intel HEX records into AVR flash. Returns total data bytes loaded.
fn load_ihex(sys: &mut Atmega328pSystem, data: &[u8]) -> Result<usize, String> {
    let text =
        std::str::from_utf8(data).map_err(|e| format!("HEX file is not valid UTF-8: {}", e))?;
    let reader = ihex::Reader::new(text);
    let mut base_addr: u32 = 0;
    let mut bytes_loaded = 0;

    for result in reader {
        let record = result.map_err(|e| format!("HEX parse error: {}", e))?;
        match record {
            ihex::Record::Data { offset, value } => {
                let addr = base_addr + offset as u32;
                bytes_loaded += value.len();
                sys.load_flash(addr as usize, &value);
            }
            ihex::Record::ExtendedLinearAddress(upper) => {
                base_addr = (upper as u32) << 16;
            }
            ihex::Record::ExtendedSegmentAddress(segment) => {
                base_addr = (segment as u32) << 4;
            }
            ihex::Record::EndOfFile => break,
            _ => {}
        }
    }
    sys.cpu.pc = sys.flash_controller.reset_pc();
    Ok(bytes_loaded)
}

impl BoardControl for ArduinoUnoSystem {
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        if index == 0 {
            self.system.push_uart_rx(byte);
        }
    }

    fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> UartRxAccept {
        if index == 0 {
            self.system.push_uart_rx_timed(byte)
        } else {
            UartRxAccept::UnknownPort
        }
    }
    fn push_uart_rx_paced_error(
        &mut self,
        index: u8,
        byte: u8,
        error: mimop_core::fault::UartLineError,
    ) -> UartRxAccept {
        if index == 0 {
            self.system.push_uart_rx_error_timed(byte, error)
        } else {
            UartRxAccept::UnknownPort
        }
    }

    /// ATmega328P has a single USART, so only port 0 is addressable; a
    /// request for any other index is a no-op rather than a silent
    /// mis-application to USART0.
    fn set_uart_rx_baud_override(&mut self, index: u8, baud: Option<u32>) {
        if index == 0 {
            self.system.set_uart_rx_baud_override(baud);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimop_core::board_io::{BoardInput, BoardSignals};

    /// UCSR0B (0xC1) bit 4 = RXEN0.
    fn enable_rx(sys: &mut ArduinoUnoSystem) {
        sys.system.usart0.io_write(0xC1, 1 << 4);
    }

    #[test]
    fn host_adc_shadow_survives_warm_reset_and_rejects_invalid_input() {
        let mut board = ArduinoUnoSystem::new();
        assert_eq!(board.host_adc_millivolts(0), None);
        board.set_adc_voltage(0, 1.650).unwrap();
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        assert!(board.set_adc_voltage(6, 2.0).is_err());
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        assert!(board.set_adc_voltage(0, f64::NAN).is_err());
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
        board.reset().unwrap();
        assert_eq!(board.host_adc_millivolts(0), Some(1650));
    }

    #[test]
    fn paced_rx_reports_why_a_cold_boot_paste_is_refused() {
        // Both refusals must be distinguishable, so the host can tell
        // "firmware has not enabled the receiver" from
        // "firmware has not programmed the baud generator".
        let mut sys = ArduinoUnoSystem::new();
        assert_eq!(
            sys.push_uart_rx_paced(0, b'A'),
            UartRxAccept::ReceiverDisabled
        );
        enable_rx(&mut sys);
        assert_eq!(
            sys.push_uart_rx_paced(0, b'A'),
            UartRxAccept::BaudUnconfigured
        );
        // UBRR0L = 103 → 9600 baud @ 16 MHz.
        sys.system.usart0.io_write(0xC4, 103);
        assert!(sys.push_uart_rx_paced(0, b'A').is_accepted());
        // Single-USART part: any other port is unknown, not USART0.
        assert_eq!(sys.push_uart_rx_paced(1, b'A'), UartRxAccept::UnknownPort);
    }

    #[test]
    fn baud_override_is_honoured_and_scoped_to_port_0() {
        // The AVR has a paced RX model, so the override must actually pin
        // the cadence rather than being silently ignored by the trait
        // default — including as the escape hatch for a firmware that has
        // not (yet) programmed UBRR0.
        let mut sys = ArduinoUnoSystem::new();
        enable_rx(&mut sys);
        sys.set_uart_rx_baud_override(0, Some(9600));
        assert_eq!(sys.system.usart0.rx_baud_override(), Some(9600));
        assert!(
            sys.push_uart_rx_paced(0, b'A').is_accepted(),
            "an override supplies the missing line rate"
        );
        assert_eq!(sys.system.usart0.rx_frame_cycles(), 16_000_000 * 10 / 9600);

        // A non-existent port must not be redirected onto USART0.
        sys.set_uart_rx_baud_override(1, Some(115_200));
        assert_eq!(sys.system.usart0.rx_baud_override(), Some(9600));

        sys.set_uart_rx_baud_override(0, None);
        assert_eq!(sys.system.usart0.rx_baud_override(), None);
    }

    #[test]
    fn rtt_capability_is_none_for_a_non_rtt_board() {
        // The AVR board has no RTT at all, so the single capability method
        // must stay `None` (the trait default). This is the negative half of
        // the "both-or-neither" invariant — the positive half lives in the
        // RP2040 / RP2350 board crates.
        let mut sys = ArduinoUnoSystem::new();
        assert!(sys.rtt_capability().is_none());

        // Also through a trait object, which is how the CLI / web bridge
        // hold boards.
        let board: &mut dyn BoardSystem = &mut sys;
        assert!(board.rtt_capability().is_none());
    }

    #[test]
    fn new_system() {
        let sys = ArduinoUnoSystem::new();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), Tick(0));
        assert!(!sys.led_on());
        assert_eq!(sys.sys_clk_hz(), 16_000_000);
    }

    #[test]
    fn lenient_mmio_is_accepted_as_the_existing_io_register_behaviour() {
        use mimop_core::board::MmioPolicy;

        let mut sys = ArduinoUnoSystem::new();
        assert_eq!(sys.mmio_policy(), Some(MmioPolicy::Strict));
        sys.set_mmio_policy(MmioPolicy::Lenient).unwrap();
        assert_eq!(sys.mmio_policy(), Some(MmioPolicy::Lenient));
        assert!(sys.lenient_mmio_warnings().is_empty());

        sys.load_firmware(b":00000001FF\n").unwrap();
        assert_eq!(sys.mmio_policy(), Some(MmioPolicy::Lenient));
        sys.set_mmio_policy(MmioPolicy::Strict).unwrap();
        assert_eq!(sys.mmio_policy(), Some(MmioPolicy::Strict));
    }

    #[test]
    fn led_on_when_pb5_output_high() {
        let mut sys = ArduinoUnoSystem::new();
        // LDI R16, 0x20 (bit 5) → 0xE200:
        // LDI: 1110_KKKK_dddd_KKKK, d=0 (R16), K=0x20
        // K=0x20: K[7:4]=0010, K[3:0]=0000
        // 1110_0010_0000_0000 = 0xE200
        sys.soc_mut().load_flash(0, &0xE200u16.to_le_bytes()); // LDI R16, 0x20

        // OUT DDRB(0x04), R16: 1011_1_00_1_0000_0100 = 0xB904
        sys.soc_mut().load_flash(2, &0xB904u16.to_le_bytes()); // OUT DDRB, R16

        // OUT PORTB(0x05), R16: A=0x05 → A[5:4]=00, A[3:0]=0101
        // 1011_1_00_1_0000_0101 = 0xB905
        sys.soc_mut().load_flash(4, &0xB905u16.to_le_bytes()); // OUT PORTB, R16

        // RJMP -1 (loop)
        sys.soc_mut().load_flash(6, &0xCFFFu16.to_le_bytes());

        for _ in 0..3 {
            sys.step_one();
        }

        assert!(sys.led_on());
        assert_eq!(sys.led_states(), LedStates::Single { on: true });
    }

    #[test]
    fn uart_tx_via_board_system() {
        let mut sys = ArduinoUnoSystem::new();
        // Enable TXEN0 and send 'A' via STS
        sys.soc_mut().load_flash(0, &0xE008u16.to_le_bytes()); // LDI R16, 0x08
        sys.soc_mut().load_flash(2, &0x9300u16.to_le_bytes()); // STS word1
        sys.soc_mut().load_flash(4, &0x00C1u16.to_le_bytes()); // STS 0xC1 (UCSR0B)
        sys.soc_mut().load_flash(6, &0xE410u16.to_le_bytes()); // superseded by corrected encoding below
        // 0x41: K=0100_0001, K[7:4]=0100, K[3:0]=0001
        // 1110_0100_0000_0001 = 0xE401
        sys.soc_mut().load_flash(6, &0xE401u16.to_le_bytes()); // LDI R16, 0x41 ('A')
        sys.soc_mut().load_flash(8, &0x9300u16.to_le_bytes()); // STS word1
        sys.soc_mut().load_flash(10, &0x00C6u16.to_le_bytes()); // STS 0xC6 (UDR0)

        for _ in 0..4 {
            sys.step_one();
        }

        let tx = sys.drain_uart_tx(0);
        assert_eq!(tx, b"A");
    }

    // BoardSystem default impls of dma_snapshot_json / pio_snapshot_json
    // return "{}" for non-RP2350 boards (AVR has no DMA / PIO surface).
    #[test]
    fn dma_pio_snapshot_json_defaults_to_empty_object_on_avr() {
        let sys = ArduinoUnoSystem::new();
        assert_eq!(sys.dma_snapshot_json(), "{}");
        assert_eq!(sys.pio_snapshot_json(), "{}");
    }

    #[test]
    fn snapshot_all_json_reports_arduino_uno_board_with_avr_cpu() {
        let sys = ArduinoUnoSystem::new();
        let json = sys.snapshot_all_json();
        let v: serde_json::Value = serde_json::from_str(&json).expect("valid envelope JSON");

        assert_eq!(v["board"].as_str(), Some("arduino-uno"));
        assert_eq!(v["schema_version"].as_u64(), Some(1));
        assert_eq!(v["tick"].as_u64(), Some(0));
        // AVR has no DMA / PIO — sections stay at the trait default `{}`.
        assert_eq!(v["dma"], serde_json::json!({}));
        assert_eq!(v["pio"], serde_json::json!({}));
        // Capabilities also default to `{}` (no advertised counts).
        assert_eq!(v["capabilities"], serde_json::json!({}));
        // CPU section: AVR arch_name + at least the r0..r31 GPR set.
        let arch = v["cpu"]["arch_name"].as_str().unwrap();
        assert!(arch.contains("AVR"), "expected AVR arch_name, got {arch:?}");
        let regs = v["cpu"]["registers"].as_array().unwrap();
        assert!(
            !regs.is_empty(),
            "AVR must expose at least r0..r31 through snapshot_all_json"
        );
        let names: Vec<&str> = regs.iter().map(|e| e["name"].as_str().unwrap()).collect();
        assert!(names.iter().any(|n| n.eq_ignore_ascii_case("r0")));
        // AVR GPRs are 8-bit; the envelope must preserve the width.
        let r0 = regs
            .iter()
            .find(|e| e["name"].as_str().unwrap().eq_ignore_ascii_case("r0"))
            .expect("r0 entry");
        assert_eq!(r0["bit_width"].as_u64(), Some(8));
    }
}

#[cfg(test)]
mod board_io_contract_tests {
    use super::*;
    use mimop_core::board_io::{BoardInput, BoardSignals, GpioDrive, InputError};

    #[test]
    fn host_drive_and_release_are_sampled_and_reported() {
        let mut board = ArduinoUnoSystem::new();
        assert_eq!(board.input_capabilities().gpio_drive_mask, (1u64 << 23) - 1);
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
            board.drive_gpio(23, Some(true)),
            Err(InputError::InvalidArgument(_))
        ));
        assert!(board.input_capabilities().reset);
        board.drive_gpio(LED_PIN, Some(true)).unwrap();
        board.drive_gpio(17, Some(true)).unwrap();
        board.system.gpio.portb.ddr = 1 << LED_PIN;
        board.system.gpio.portb.set_port(1 << LED_PIN);
        assert!(board.led_on());
        let drive = board.external_gpio_drive();
        let pads = board.gpio_pad_levels();
        board.reset().unwrap();
        assert_eq!(board.external_gpio_drive(), drive);
        assert_eq!(board.gpio_pad_levels(), pads);
        assert!(!board.led_on());
    }

    #[test]
    fn aliases_and_uart_capabilities_match_board() {
        let board = ArduinoUnoSystem::new();
        assert_eq!(board.pin_by_name("GP2"), Some(2));
        assert_eq!(board.pin_label(2), "D10");
        assert_eq!(board.input_capabilities().paced_uart_ports, 1);
        assert_eq!(board.uart_tx_line_config(7), None);
    }
}

impl mimop_core::board_io::BoardInput for ArduinoUnoSystem {
    fn fault_capabilities(&self) -> mimop_core::fault::FaultCapabilities {
        use mimop_core::fault::UartLineError::{Break, Framing, Parity};
        mimop_core::fault::FaultCapabilities {
            registers: vec![(0, mimop_core::fault::avr_register_names())],
            flash: vec![mimop_core::fault::MemRegion {
                name: "FLASH".into(),
                base: 0,
                len: mimop_atmega328p::system::FLASH_SIZE as u64,
            }],
            sram: vec![mimop_core::fault::MemRegion {
                name: "SRAM".into(),
                base: mimop_atmega328p::bus::Atmega328pBus::SRAM_FAULT_BASE,
                len: mimop_atmega328p::bus::Atmega328pBus::SRAM_FAULT_LEN,
            }],
            uart_rx_errors: vec![(0, vec![Framing, Parity, Break])],
            watchdog_reset: true,
            dma_channels: 0,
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
                self.system.bus.inject_sram_xor(*addr, *xor)
            }
            mimop_core::fault::Fault::WatchdogReset => {
                self.system.wdt_system_reset();
                Ok(())
            }
            _ => Err(mimop_core::board_io::InputError::Unsupported(
                fault.kind_name().into(),
            )),
        }
    }

    fn input_capabilities(&self) -> mimop_core::board_io::InputCapabilities {
        mimop_core::board_io::InputCapabilities {
            gpio_drive_mask: (1u64 << 23) - 1,
            buttons: Vec::new(),
            adc_channels: 0b11_1111,
            paced_uart_ports: 1,
            ethernet: false,
            usb: false,
            reset: true,
        }
    }
    fn drive_gpio(
        &mut self,
        pin: u8,
        level: Option<bool>,
    ) -> Result<(), mimop_core::board_io::InputError> {
        if pin >= 23 {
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
        self.apply_host_drive();
        Ok(())
    }
    fn reset(&mut self) -> Result<(), mimop_core::board_io::InputError> {
        self.system.external_reset();
        Ok(())
    }
    fn set_adc_voltage(
        &mut self,
        channel: u8,
        volts: f64,
    ) -> Result<(), mimop_core::board_io::InputError> {
        if channel > 5 || !volts.is_finite() || volts < 0.0 || volts > u32::MAX as f64 / 1000.0 {
            return Err(mimop_core::board_io::InputError::InvalidArgument(format!(
                "ADC {channel} voltage {volts}"
            )));
        }
        let mv = (volts * 1000.0 + 0.5) as u32;
        self.system.adc.set_channel_input_mv(channel as usize, mv);
        self.host_adc[channel as usize] = Some(mv);
        Ok(())
    }
}

impl mimop_core::board_io::BoardSignals for ArduinoUnoSystem {
    fn gpio_pad_levels(&self) -> Option<u64> {
        let gpio = &self.system.gpio;
        Some(
            u64::from(gpio.portb.read_pin())
                | (u64::from(gpio.portc.read_pin() & 0x7f) << 8)
                | (u64::from(gpio.portd.read_pin()) << 15),
        )
    }
    fn external_gpio_drive(&self) -> mimop_core::board_io::GpioDrive {
        self.host_drive
    }
    fn host_adc_millivolts(&self, channel: u8) -> Option<u32> {
        self.host_adc.get(channel as usize).copied().flatten()
    }
    fn uart_tx_line_config(&self, port: u8) -> Option<mimop_core::board_io::UartLineConfig> {
        (port == 0)
            .then(|| self.system.usart0.tx_line_config())
            .flatten()
    }
    fn uart_rx_line_config(&self, port: u8) -> Option<mimop_core::board_io::UartLineConfig> {
        (port == 0)
            .then(|| self.system.usart0.rx_line_config())
            .flatten()
    }
    fn pin_by_name(&self, name: &str) -> Option<u8> {
        if let Some(pin) = mimop_core::board_io::default_pin_by_name(name) {
            return (pin < 23).then_some(pin);
        }
        let n = name.trim().to_ascii_lowercase();
        if let Some(index) = n.strip_prefix('d').and_then(|n| n.parse::<u8>().ok()) {
            return match index {
                0..=7 => Some(15 + index),
                8..=13 => Some(index - 8),
                _ => None,
            };
        }
        if let Some(index) = n.strip_prefix('a').and_then(|n| n.parse::<u8>().ok()) {
            return (index < 6).then_some(8 + index);
        }
        let (base, digits) = if let Some(n) = n.strip_prefix("pb") {
            (0, n)
        } else if let Some(n) = n.strip_prefix("pc") {
            (8, n)
        } else {
            let n = n.strip_prefix("pd")?;
            (15, n)
        };
        let bit = digits.parse::<u8>().ok()?;
        (bit < if base == 8 { 7 } else { 8 }).then_some(base + bit)
    }
    fn pin_label(&self, pin: u8) -> String {
        match pin {
            0..=5 => format!("D{}", pin + 8),
            8..=13 => format!("A{}", pin - 8),
            15..=22 => format!("D{}", pin - 15),
            _ => format!("gpio{pin}"),
        }
    }
}

#[cfg(test)]
mod board_io_detail_tests {
    use super::*;
    use mimop_core::board::{BoardControl, BoardSystem};
    use mimop_core::board_io::{BoardInput, BoardSignals, UartParity};

    #[test]
    fn firmware_samples_host_input_on_next_instruction() {
        let mut board = ArduinoUnoSystem::new();
        board.soc_mut().gpio.portb.ddr = 0xff;
        for (i, instruction) in [0xB109u16, 0xB905, 0xCFFD].iter().enumerate() {
            board
                .soc_mut()
                .load_flash(i * 2, &instruction.to_le_bytes());
        }
        board.drive_gpio(17, Some(true)).unwrap();
        BoardSystem::step_one(&mut board);
        BoardSystem::step_one(&mut board);
        assert_ne!(board.soc().gpio.portb.port() & 4, 0);
    }

    #[test]
    fn driven_transition_sets_int0_edge_flag() {
        let mut board = ArduinoUnoSystem::new();
        board.soc_mut().load_flash(0, &0xCFFFu16.to_le_bytes());
        board.drive_gpio(17, Some(false)).unwrap();
        board.soc_mut().extint.prime_pins(0, 0, 0);
        board.soc_mut().extint.io_write(0x69, 0b11);
        board.soc_mut().extint.io_write(0x3D, 1);
        board.drive_gpio(17, Some(true)).unwrap();
        BoardSystem::step_one(&mut board);
        assert!(board.soc().extint.int0_pending());
    }

    #[test]
    fn drive_survives_firmware_reload() {
        let mut board = ArduinoUnoSystem::new();
        board.drive_gpio(2, Some(true)).unwrap();
        let _ = BoardSystem::load_elf(&mut board, &[]);
        assert_eq!(board.external_gpio_drive().level & 4, 4);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
    }

    #[test]
    fn uart_line_config_uses_programmed_registers_and_rx_override() {
        let mut board = ArduinoUnoSystem::new();
        assert_eq!(board.uart_tx_line_config(0), None);
        board.soc_mut().usart0.io_write(0xC4, 103);
        let tx = board.uart_tx_line_config(0).unwrap();
        assert_eq!(
            (
                tx.bit_ticks_num,
                tx.bit_ticks_den,
                tx.data_bits,
                tx.parity,
                tx.stop_bits
            ),
            (1664, 1, 8, UartParity::None, 1)
        );
        BoardControl::set_uart_rx_baud_override(&mut board, 0, Some(9600));
        let rx = board.uart_rx_line_config(0).unwrap();
        assert_eq!(rx.bit_ticks_den, 9600);
        assert_eq!(rx.bit_ticks_num, BoardSystem::sys_clk_hz(&board));
    }
    #[test]
    fn uno_aliases_and_pullup_release() {
        let mut board = ArduinoUnoSystem::new();
        assert_eq!(board.pin_by_name("D0"), Some(15));
        assert_eq!(board.pin_by_name("D13"), Some(5));
        assert_eq!(board.pin_by_name("A5"), Some(13));
        assert_eq!(board.pin_by_name("PB5"), Some(5));
        assert_eq!(board.pin_by_name("PD2"), Some(17));
        board.soc_mut().gpio.portb.set_port(1 << 2);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
        board.drive_gpio(2, Some(false)).unwrap();
        assert_eq!(board.gpio_pad_levels().unwrap() & 4, 0);
        board.drive_gpio(2, None).unwrap();
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
    }

    #[test]
    fn buttons_are_not_advertised() {
        let mut board = ArduinoUnoSystem::new();
        assert!(board.input_capabilities().buttons.is_empty());
        assert!(matches!(
            board.set_button("bootsel", true),
            Err(mimop_core::board_io::InputError::Unsupported(_))
        ));
    }

    #[test]
    fn adc_channels_accept_voltage_and_reject_invalid_values() {
        let mut board = ArduinoUnoSystem::new();
        assert_eq!(board.input_capabilities().adc_channels, 0b11_1111);
        board.set_adc_voltage(0, 1.1).unwrap();
        board.soc_mut().adc.io_write(0x7C, 0xC0);
        board.soc_mut().adc.io_write(0x7A, (1 << 7) | (1 << 6) | 7);
        for _ in 0..(25 * 128) {
            board.soc_mut().adc.tick();
        }
        assert_eq!(board.soc().adc.observable_result(), 1023);
        assert!(matches!(
            board.set_adc_voltage(6, 1.0),
            Err(mimop_core::board_io::InputError::InvalidArgument(_))
        ));
        assert!(matches!(
            board.set_adc_voltage(0, f64::INFINITY),
            Err(mimop_core::board_io::InputError::InvalidArgument(_))
        ));
    }
}
