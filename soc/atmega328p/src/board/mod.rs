//! Arduino UNO board profile for the mimop ATmega328P emulator.
//!
//! This crate provides `ArduinoUno`, a board-level wrapper around
//! `Atmega328pSystem` with UNO-specific fixed wiring: LED on D13 (PB5),
//! 16 MHz resonator, and Arduino pin mapping.

mod components;
pub mod state;

use crate::system::Atmega328pSystem;
use mimop::board::{
    Board as BoardTrait, GpioSnapshot, LedStates, LoadResult, MmioPolicy, UartRxAccept,
};
use mimop::time::Tick;
use mimop::{
    board_io::{I2cResult, I2cTransfer, InputError, SpiResult, SpiTransfer},
    bus_component::{BusComponentInfo, BusComponentSpec},
    components::bus_wiring::PinWiring,
};

/// Arduino UNO D13 LED pin: PB5 = linear pin 5.
#[cfg(test)]
const LED_PIN: u8 = 5;

pub trait Wiring: Sized {
    const ID: &'static str;
    const LED_PIN: u8;
    const SIGNALS: &'static [(&'static str, u8)] = &[];
    const SCHEMA_VERSION: u32 = 10;
    const VARIANT: mimop::errata::ChipVariant = DEFAULT_VARIANT;
    fn connect(_board: &mut Board<Self>) {}
}

#[cfg(test)]
struct TestWiring;
#[cfg(test)]
impl Wiring for TestWiring {
    const ID: &'static str = "arduino-uno";
    const LED_PIN: u8 = LED_PIN;
}
#[cfg(test)]
type ArduinoUno = Board<TestWiring>;

/// The AREF pin in the list of analog inputs, after ADC0-ADC7.
const AREF_CHANNEL: u8 = 8;
/// Input channel of the supply, VCC and AVCC.
const VCC_CHANNEL: u8 = 9;

/// Board-level wrapper around [`Atmega328pSystem`] with UNO fixed wiring
/// (D13 LED on PB5).
pub struct Board<W> {
    wiring: std::marker::PhantomData<W>,
    config: Option<std::sync::Arc<mimop::definition::BoardConfig>>,
    system: Atmega328pSystem,
    host_drive: mimop::board_io::GpioDrive,
    host_adc: [Option<u32>; VCC_CHANNEL as usize + 1],
    firmware_fingerprint: Option<[u8; 32]>,
    mmio_policy: MmioPolicy,
}

impl<W: Wiring> Board<W> {
    pub fn configured(mut self, config: std::sync::Arc<mimop::definition::BoardConfig>) -> Self {
        // Another package is another chip; the same one keeps what is loaded.
        if let Some(package) = config.package
            && package != self.system.variant().package
            && crate::errata::REGISTRY.packages.contains(&package)
        {
            let mut silicon = mimop::errata::ErrataConfig::new(self.system.variant());
            silicon.variant.package = package;
            self = Self::with_errata(silicon).expect("registered package");
        }
        self.config = Some(config);
        self
    }

    /// SHA-256 of the exact firmware image bytes passed to the loader.
    pub fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        self.firmware_fingerprint
    }

    /// Record the firmware image provenance used in a saved-state header.
    pub fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        self.firmware_fingerprint = fingerprint;
    }

    pub fn new() -> Self {
        Self::with_errata(mimop::errata::ErrataConfig::new(W::VARIANT)).expect("valid default")
    }
    pub fn with_errata(
        config: mimop::errata::ErrataConfig,
    ) -> Result<Self, mimop::errata::ErrataError> {
        Self::with_resolved(crate::errata::REGISTRY.configure(&config)?)
    }
    pub fn with_resolved(
        resolved: mimop::errata::ResolvedErrata,
    ) -> Result<Self, mimop::errata::ErrataError> {
        let mut board = Self {
            wiring: std::marker::PhantomData,
            config: None,
            system: Atmega328pSystem::with_resolved(resolved)?,
            host_drive: mimop::board_io::GpioDrive::default(),
            host_adc: Default::default(),
            firmware_fingerprint: None,
            mmio_policy: MmioPolicy::Strict,
        };
        board.apply_host_drive();
        W::connect(&mut board);
        Ok(board)
    }

    // CLKO requires two samples per CPU period, including during reset.
    fn ticks_per_cycle(&self) -> u64 {
        1 + u64::from(self.system.clock_output())
    }
    fn step_pins(&mut self, step: impl FnOnce(&mut Atmega328pSystem) -> Option<Tick>) -> bool {
        let s = &mut self.system;
        s.pin_edges.get_or_insert_default().clear();
        if !s.clock_output() {
            return step(s).is_some();
        }
        let start = s.current_tick.0;
        let mut pads = s.gpio.pads();
        let mut oe = u64::from(s.gpio.output_enable_bitmask());
        let running = matches!(s.sleep_mode(), None | Some(crate::system::SleepMode::Idle));
        let ok = step(s).is_some();
        let events = s.pin_edges.take().unwrap_or_default();
        let edges = s.pin_edges.get_or_insert_default();
        let mut events = events.into_iter().peekable();
        for cycle in start..s.current_tick.0 {
            if let Some((_, p, d)) = events.next_if(|e| e.0 == cycle) {
                pads = p;
                oe = d;
            }
            if cycle != start {
                edges.push((2 * cycle, pads, oe));
            }
            if running {
                edges.push((2 * cycle + 1, pads | 1, oe));
            }
        }
        ok
    }
    fn paced(&self, result: UartRxAccept) -> UartRxAccept {
        let scale = self.ticks_per_cycle();
        match result {
            UartRxAccept::Accepted { due_tick } => UartRxAccept::Accepted {
                due_tick: due_tick.map(|n| n * scale),
            },
            UartRxAccept::QueueFull { retry_tick } => UartRxAccept::QueueFull {
                retry_tick: retry_tick * scale,
            },
            other => other,
        }
    }

    fn fresh_system(&mut self) {
        let fuses = self.system.flash_controller.fuses;
        self.system = Atmega328pSystem::with_errata(
            self.system
                .errata()
                .config(self.system.variant(), crate::errata::REGISTRY.table),
        )
        .expect("validated silicon");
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
        self.system.observe_serial();
    }

    /// LED on D13 (PB5): true if output-enabled and high.
    pub fn led_on(&self) -> bool {
        let gpio = &self.system.gpio;
        if let Some(c) = &self.config {
            let Some((pin, low)) = c.leds[0] else {
                return false;
            };
            let (port, bit) = match pin {
                0..=7 => (&gpio.portb, pin),
                8..=14 => (&gpio.portc, pin - 8),
                15..=22 => (&gpio.portd, pin - 15),
                _ => return false,
            };
            return port.ddr() & (1 << bit) != 0 && (port.read_pin() & (1 << bit) != 0) != low;
        }
        gpio.portb.ddr() & (1 << W::LED_PIN) != 0 && gpio.portb.read_pin() & (1 << W::LED_PIN) != 0
    }

    /// ADC6 and ADC7 have pins on the 32-lead packages only.
    fn adc_channels(&self) -> u32 {
        (1 << AREF_CHANNEL | 1 << VCC_CHANNEL)
            | if self.system.variant().package.ends_with("32") {
                0xff
            } else {
                0x3f
            }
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

impl<W: Wiring> Default for Board<W> {
    fn default() -> Self {
        Self::new()
    }
}

impl<W: Wiring> mimop::board::BoardDebug for Board<W> {
    fn cpu_registers(&self) -> Box<dyn mimop::board::Registers> {
        Box::new(self.system.cpu.clone())
    }
    fn read_memory(&self, addr: u64, width: mimop::assert_dsl::MemWidth) -> Option<u64> {
        self.system.read_memory_u64(addr, width)
    }
}
impl<W: Wiring> BoardTrait for Board<W> {
    fn load_elf(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        self.fresh_system();
        self.host_adc = Default::default();
        self.apply_host_drive();
        let (segments_loaded, bytes_loaded) = self.system.load_elf(data)?;
        self.firmware_fingerprint = Some(mimop::state::firmware_fingerprint(data));
        W::connect(self);
        Ok(LoadResult {
            segments_loaded,
            bytes_loaded,
            entry_point: self.system.cpu.pc * 2,
        })
    }

    fn step_one(&mut self) -> bool {
        self.step_pins(Atmega328pSystem::step_one)
    }

    fn step_one_observed(
        &mut self,
        obs: &mut dyn mimop::exec_observe::ExecObserver,
    ) -> Result<bool, String> {
        Ok(self.step_pins(|s| s.step_one_observed(obs)))
    }

    fn run_until(&mut self, limit: Tick) {
        self.system.pin_edges = None;
        self.system
            .run_until(Tick(limit.0.div_ceil(self.ticks_per_cycle())));
    }
    fn stops_at_clock_changes(&self) -> bool {
        true
    }
    fn run_until_clock_change(&mut self, limit: Tick) {
        self.system.pin_edges = None;
        self.system
            .run_cycles::<true>(Tick(limit.0.div_ceil(self.ticks_per_cycle())));
    }

    fn is_halted(&self) -> bool {
        self.system.is_halted()
    }

    fn halt_reason(&self) -> Option<&str> {
        self.system.halt_reason()
    }

    fn current_tick(&self) -> Tick {
        Tick(self.system.current_tick.0 * self.ticks_per_cycle())
    }

    fn sys_clk_hz(&self) -> u64 {
        u64::from(self.system.sys_clk_hz()) * self.ticks_per_cycle()
    }

    fn debug_summary(&self) -> String {
        self.system.debug_summary()
    }

    fn set_firmware_fingerprint(&mut self, value: Option<[u8; 32]>) {
        Self::set_firmware_fingerprint(self, value)
    }
    fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        Self::firmware_fingerprint(self)
    }
    fn state_id(&self) -> &'static str {
        self.config.as_ref().map_or(W::ID, |c| c.state_id)
    }
    fn board_name(&self) -> &'static str {
        // Must match the selector string in WebSystem::create.
        self.config.as_ref().map_or(W::ID, |c| c.id)
    }

    /// Arduino UNO firmware ships as Intel HEX at least as often as ELF
    /// (avrdude convention). Auto-detect: HEX records start with `:`.
    fn load_firmware(&mut self, data: &[u8]) -> Result<LoadResult, String> {
        if data.first() == Some(&b':') {
            self.fresh_system();
            self.host_adc = Default::default();
            self.apply_host_drive();
            let bytes_loaded = load_ihex(&mut self.system, data)?;
            self.firmware_fingerprint = Some(mimop::state::firmware_fingerprint(data));
            W::connect(self);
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

#[cfg(test)]
mod tests {
    use super::*;
    use mimop::board_io::{BoardInput, BoardSignals};

    /// UCSR0B (0xC1) bit 4 = RXEN0.
    fn enable_rx(sys: &mut ArduinoUno) {
        sys.system.usart0.io_write(0xC1, 1 << 4);
    }

    #[test]
    fn host_adc_shadow_survives_warm_reset_and_rejects_invalid_input() {
        let mut board = ArduinoUno::new();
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
        let mut sys = ArduinoUno::new();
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
        let mut sys = ArduinoUno::new();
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
        let mut sys = ArduinoUno::new();
        assert!(sys.rtt_capability().is_none());

        // Also through a trait object, which is how the CLI / web bridge
        // hold boards.
        let board: &mut dyn BoardTrait = &mut sys;
        assert!(board.rtt_capability().is_none());
    }

    #[test]
    fn new_system() {
        let sys = ArduinoUno::new();
        assert!(!sys.is_halted());
        assert_eq!(sys.current_tick(), Tick(0));
        assert!(!sys.led_on());
        assert_eq!(sys.sys_clk_hz(), 16_000_000);
    }

    #[test]
    fn lenient_mmio_is_accepted_as_the_existing_io_register_behaviour() {
        use mimop::board::MmioPolicy;

        let mut sys = ArduinoUno::new();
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
        let mut sys = ArduinoUno::new();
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
        let mut sys = ArduinoUno::new();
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
        sys.soc_mut().usart0.advance(160);

        let tx = sys.drain_uart_tx(0);
        assert_eq!(tx, b"A");
    }

    // BoardTrait default impls of dma_snapshot_json / pio_snapshot_json
    // return "{}" for non-RP2350 boards (AVR has no DMA / PIO surface).
}

#[cfg(test)]
mod board_io_contract_tests {
    use super::*;
    use mimop::board_io::{BoardInput, BoardSignals, GpioDrive, InputError};

    #[test]
    fn host_drive_and_release_are_sampled_and_reported() {
        let mut board = ArduinoUno::new();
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
        board.system.gpio.portb.set_ddr(1 << LED_PIN);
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
        let board = ArduinoUno::new();
        assert_eq!(board.pin_by_name("GP2"), Some(2));
        assert_eq!(board.pin_label(2), "D10");
        assert_eq!(board.input_capabilities().paced_uart_ports, 1);
        assert_eq!(board.uart_tx_line_config(7), None);
    }
}

impl<W: Wiring> mimop::board_io::BoardInput for Board<W> {
    fn i2c_transfer(&mut self, x: I2cTransfer) -> Result<(), InputError> {
        self.system.twi.i2c_transfer(x)
    }
    fn take_i2c_result(&mut self) -> Option<I2cResult> {
        self.system.twi.take_i2c_result()
    }
    fn spi_transfer(&mut self, transfer: SpiTransfer) -> Result<(), InputError> {
        self.system.spi.transfer(transfer)?;
        self.system.observe_serial();
        Ok(())
    }
    fn take_spi_result(&mut self) -> Option<SpiResult> {
        self.system.spi.take_result()
    }
    fn bus_component_support(&self) -> bool {
        true
    }
    fn attach_bus_component(&mut self, spec: &BusComponentSpec) -> Result<usize, InputError> {
        self.attach_wired(spec).map_err(InputError::InvalidArgument)
    }

    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        if index == 0 {
            self.system.push_uart_rx(byte);
        }
    }

    fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> UartRxAccept {
        if index == 0 {
            let result = self.system.push_uart_rx_timed(byte);
            self.paced(result)
        } else {
            UartRxAccept::UnknownPort
        }
    }
    fn push_uart_rx_paced_error(
        &mut self,
        index: u8,
        byte: u8,
        error: mimop::fault::UartLineError,
    ) -> UartRxAccept {
        if index == 0 {
            let result = self.system.push_uart_rx_error_timed(byte, error);
            self.paced(result)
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

    fn fault_capabilities(&self) -> mimop::fault::FaultCapabilities {
        use mimop::fault::UartLineError::{Break, Framing, Parity};
        mimop::fault::FaultCapabilities {
            registers: vec![(0, mimop::fault::avr_register_names())],
            flash: vec![mimop::fault::MemRegion {
                name: "FLASH".into(),
                base: 0,
                len: crate::system::FLASH_SIZE as u64,
            }],
            sram: vec![mimop::fault::MemRegion {
                name: "SRAM".into(),
                base: crate::bus::Atmega328pBus::SRAM_FAULT_BASE,
                len: crate::bus::Atmega328pBus::SRAM_FAULT_LEN,
            }],
            uart_rx_errors: vec![(0, vec![Framing, Parity, Break])],
            watchdog_reset: true,
            dma_channels: 0,
        }
    }
    fn inject_fault(
        &mut self,
        fault: &mimop::fault::Fault,
    ) -> Result<(), mimop::board_io::InputError> {
        match fault {
            mimop::fault::Fault::RegXor { core, reg, xor } => {
                self.system.inject_reg_xor(*core, reg, *xor)
            }
            mimop::fault::Fault::FlashXor { addr, xor } => {
                self.system.inject_flash_xor(*addr, *xor)
            }
            mimop::fault::Fault::SramXor { addr, xor } => {
                self.system.bus.inject_sram_xor(*addr, *xor)
            }
            mimop::fault::Fault::WatchdogReset => {
                self.system.wdt_system_reset();
                Ok(())
            }
            _ => Err(mimop::board_io::InputError::Unsupported(
                fault.kind_name().into(),
            )),
        }
    }

    fn input_capabilities(&self) -> mimop::board_io::InputCapabilities {
        mimop::board_io::InputCapabilities {
            gpio_drive_mask: (1u64 << 23) - 1,
            gpio_drive_upper: 0,
            buttons: self.config.iter().flat_map(|c| c.button_names()).collect(),
            adc_channels: self.adc_channels(),
            paced_uart_ports: 1,
            ethernet: false,
            usb: false,
            can: 0,
            supplies: [("AREF", AREF_CHANNEL), ("VCC", VCC_CHANNEL)]
                .map(|(name, channel)| mimop::board_io::Supply {
                    name: name.into(),
                    channel,
                    divider: 1,
                })
                .into(),
            reset: true,
        }
    }
    fn set_button(&mut self, name: &str, pressed: bool) -> Result<(), mimop::board_io::InputError> {
        if let Some((pin, level)) = self
            .config
            .as_ref()
            .and_then(|c| c.button_drive(name, pressed))
        {
            return self.drive_gpio(pin, level);
        }
        Err(mimop::board_io::InputError::Unsupported("button".into()))
    }
    fn drive_gpio(
        &mut self,
        pin: u8,
        level: Option<bool>,
    ) -> Result<(), mimop::board_io::InputError> {
        if pin >= 23 {
            return Err(mimop::board_io::InputError::InvalidArgument(format!(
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
    fn reset(&mut self) -> Result<(), mimop::board_io::InputError> {
        self.system.external_reset();
        Ok(())
    }
    fn set_adc_voltage(
        &mut self,
        channel: u8,
        volts: f64,
    ) -> Result<(), mimop::board_io::InputError> {
        if channel > VCC_CHANNEL
            || self.adc_channels() >> channel & 1 == 0
            || !volts.is_finite()
            || volts < 0.0
            || volts > u32::MAX as f64 / 1000.0
        {
            return Err(mimop::board_io::InputError::InvalidArgument(format!(
                "ADC {channel} voltage {volts}"
            )));
        }
        let mv = (volts * 1000.0 + 0.5) as u32;
        if channel == AREF_CHANNEL {
            let vcc = self.system.supply_mv();
            if mv > vcc {
                return Err(mimop::board_io::InputError::InvalidArgument(format!(
                    "AREF voltage {volts}: the supply of the chip, {} V, is the limit",
                    f64::from(vcc) / 1000.0
                )));
            }
            // Zero takes the source off the pin.
            self.system.adc.set_aref_mv((mv > 0).then_some(mv));
        } else if channel == VCC_CHANNEL {
            if mv > 5500 {
                return Err(mimop::board_io::InputError::InvalidArgument(format!(
                    "VCC voltage {volts}: the chip allows up to 5.5 V"
                )));
            }
            self.system.set_supply_mv(mv);
        } else {
            self.system.adc.set_channel_input_mv(channel as usize, mv);
        }
        self.host_adc[channel as usize] = Some(mv);
        Ok(())
    }
}

impl<W: Wiring> mimop::board_io::BoardSignals for Board<W> {
    fn bus_components(&self) -> Vec<BusComponentInfo> {
        self.wired_info()
    }

    fn framebuffer(&self) -> Option<mimop::board_io::Framebuffer<'_>> {
        use mimop::components::spi_target::SpiComponent;
        let usart = self.system.usart0.port.components();
        let mut components = self.system.spi.port.components().iter().chain(usart);
        components.find_map(|peer| match &peer.model {
            SpiComponent::St7789(display) => Some(display.frame()),
            _ => None,
        })
    }

    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.system.usart0.drain_tx(),
            _ => Vec::new(),
        }
    }
    fn led_states(&self) -> LedStates {
        if self.config.as_ref().is_some_and(|c| c.leds[0].is_none()) {
            return LedStates::None;
        }
        LedStates::Single { on: self.led_on() }
    }
    fn pin_functions(&self, pin: u8) -> Vec<mimop::board_io::PinFunction> {
        if pin >= 23 && self.adc_channels() == 0x3f {
            return Vec::new();
        }
        crate::pin_functions::functions(pin)
    }
    fn selected_pin_functions(&self, pin: u8) -> u32 {
        crate::pin_functions::selected(&self.system, pin)
    }
    fn gpio_output_state(&self) -> GpioSnapshot {
        GpioSnapshot::<u32> {
            output: self.system.gpio.output_bitmask(),
            output_enable: self.system.gpio.output_enable_bitmask(),
            pin_count: 23,
        }
        .into()
    }

    fn gpio_step_edges(&self) -> &[(u64, u64, u64)] {
        let edges = self.system.pin_edges.as_deref().unwrap_or_default();
        &edges[..edges.partition_point(|e| e.0 < self.current_tick().0)]
    }
    fn gpio_pad_levels(&self) -> Option<u64> {
        Some(self.system.gpio.pads())
    }
    fn external_gpio_drive(&self) -> mimop::board_io::GpioDrive {
        self.host_drive
    }
    fn host_adc_millivolts(&self, channel: u8) -> Option<u32> {
        self.host_adc.get(channel as usize).copied().flatten()
    }
    fn uart_tx_line_config(&self, port: u8) -> Option<mimop::board_io::UartLineConfig> {
        (port == 0)
            .then(|| self.system.usart0.tx_line_config())
            .flatten()
            .map(|mut line| {
                line.bit_ticks_num *= self.ticks_per_cycle();
                line
            })
    }
    fn uart_rx_line_config(&self, port: u8) -> Option<mimop::board_io::UartLineConfig> {
        (port == 0)
            .then(|| self.system.usart0.rx_line_config())
            .flatten()
            .map(|mut line| {
                line.bit_ticks_num *= self.ticks_per_cycle();
                line
            })
    }
    fn signal_names(&self) -> Vec<(&str, u8)> {
        self.config.as_ref().map_or_else(
            || W::SIGNALS.to_vec(),
            |c| {
                c.names
                    .iter()
                    .map(|(name, pin)| (name.as_str(), *pin))
                    .collect()
            },
        )
    }
    fn pin_by_name(&self, name: &str) -> Option<u8> {
        if let Some(c) = &self.config {
            return c
                .pin(name)
                .or_else(|| mimop::board_io::default_pin_by_name(name).filter(|p| *p < 23));
        }
        if let Some(pin) = mimop::board_io::default_pin_by_name(name) {
            return (pin < 23).then_some(pin);
        }
        if let Some((_, pin)) = W::SIGNALS
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name.trim()))
        {
            return Some(*pin);
        }
        let n = name.trim().to_ascii_lowercase();
        if W::SIGNALS.is_empty() {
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
        if let Some(c) = &self.config {
            return c.label(pin);
        }
        if let Some((label, _)) = W::SIGNALS.iter().find(|(_, p)| *p == pin) {
            return label.to_string();
        }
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
    use mimop::board::Board as BoardTrait;
    use mimop::board_io::{BoardInput, BoardSignals, UartParity};

    #[test]
    fn firmware_samples_host_input_on_next_instruction() {
        let mut board = ArduinoUno::new();
        board.soc_mut().gpio.portb.set_ddr(0xff);
        for (i, instruction) in [0xB109u16, 0xB905, 0xCFFD].iter().enumerate() {
            board
                .soc_mut()
                .load_flash(i * 2, &instruction.to_le_bytes());
        }
        board.drive_gpio(17, Some(true)).unwrap();
        BoardTrait::step_one(&mut board);
        BoardTrait::step_one(&mut board);
        assert_ne!(board.soc().gpio.portb.port() & 4, 0);
    }

    #[test]
    fn driven_transition_sets_int0_edge_flag() {
        let mut board = ArduinoUno::new();
        board.soc_mut().load_flash(0, &0xCFFFu16.to_le_bytes());
        board.drive_gpio(17, Some(false)).unwrap();
        board.soc_mut().extint.prime_pins(0, 0, 0);
        board.soc_mut().extint.io_write(0x69, 0b11);
        board.soc_mut().extint.io_write(0x3D, 1);
        board.drive_gpio(17, Some(true)).unwrap();
        BoardTrait::step_one(&mut board);
        assert!(board.soc().extint.int0_pending());
    }

    #[test]
    fn drive_survives_firmware_reload() {
        let mut board = ArduinoUno::new();
        board.drive_gpio(2, Some(true)).unwrap();
        let _ = BoardTrait::load_elf(&mut board, &[]);
        assert_eq!(board.external_gpio_drive().level & 4, 4);
        assert_ne!(board.gpio_pad_levels().unwrap() & 4, 0);
    }

    #[test]
    fn uart_line_config_uses_programmed_registers_and_rx_override() {
        let mut board = ArduinoUno::new();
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
        BoardInput::set_uart_rx_baud_override(&mut board, 0, Some(9600));
        let rx = board.uart_rx_line_config(0).unwrap();
        assert_eq!(rx.bit_ticks_den, 9600);
        assert_eq!(rx.bit_ticks_num, BoardTrait::sys_clk_hz(&board));
    }
    #[test]
    fn uno_aliases_and_pullup_release() {
        let mut board = ArduinoUno::new();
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
        let mut board = ArduinoUno::new();
        assert!(board.input_capabilities().buttons.is_empty());
        assert!(matches!(
            board.set_button("bootsel", true),
            Err(mimop::board_io::InputError::Unsupported(_))
        ));
    }

    #[test]
    fn aref_takes_a_voltage_up_to_the_supply() {
        let mut board = ArduinoUno::new();
        let caps = board.input_capabilities();
        let aref = caps.supply("aref").expect("the pin is an input").channel;
        board.set_adc_voltage(0, 1.0).unwrap();
        board.set_adc_voltage(aref, 4.0).unwrap();
        assert!(board.set_adc_voltage(aref, 5.1).is_err());
        let convert = |board: &mut ArduinoUno| {
            let adc = &mut board.soc_mut().adc;
            adc.io_write(0x7A, 0xc0);
            adc.advance(51);
            adc.observable_result()
        };
        assert_eq!(convert(&mut board), 256);
        let mut fork = board.fork().unwrap();
        assert_eq!(fork.host_adc_millivolts(aref), Some(4000));
        assert_eq!(convert(&mut fork), 256);
        board.set_adc_voltage(aref, 0.0).unwrap();
        assert_eq!(convert(&mut board), 1023, "nothing holds the pin");
    }

    #[test]
    fn vcc_is_an_input_that_resets_the_chip() {
        let mut board = ArduinoUno::new();
        board.system.flash_controller.fuses.extended = 0xfd;
        let caps = board.input_capabilities();
        let vcc = caps.supply("vcc").unwrap().channel;
        assert!(board.set_adc_voltage(vcc, 5.6).is_err());
        board.set_adc_voltage(vcc, 2.0).unwrap();
        assert_eq!(board.host_adc_millivolts(vcc), Some(2000));
        let fork = board.fork().unwrap();
        assert_eq!(
            (fork.system.supply_mv(), fork.system.wdt.mcusr()),
            (2000, 5)
        );
    }

    #[test]
    fn adc_channels_accept_voltage_and_reject_invalid_values() {
        let mut board = ArduinoUno::new();
        assert_eq!(board.input_capabilities().adc_channels, 0b11_0011_1111);
        board.set_adc_voltage(0, 1.1).unwrap();
        board.soc_mut().adc.io_write(0x7C, 0xC0);
        board.soc_mut().adc.io_write(0x7A, (1 << 7) | (1 << 6) | 7);
        for _ in 0..(26 * 128) {
            board.soc_mut().adc.tick();
        }
        assert_eq!(board.soc().adc.observable_result(), 1023);
        assert!(matches!(
            board.set_adc_voltage(6, 1.0),
            Err(mimop::board_io::InputError::InvalidArgument(_))
        ));
        assert!(matches!(
            board.set_adc_voltage(0, f64::INFINITY),
            Err(mimop::board_io::InputError::InvalidArgument(_))
        ));
    }
}

#[cfg(test)]
#[test]
fn external_wait_reaches_deadline_and_resumes() {
    let mut board = ArduinoUno::new();
    board.system.cpu.r[16] = 5;
    board
        .system
        .load_flash(0, &[3, 0xbf, 0x88, 0x95, 0xff, 0xcf]);
    board.system.gpio.portd.set_host_input(4, 4);
    board.system.extint.io_write(0x3d, 1);
    board.run_until(Tick(100000));
    assert_eq!(board.current_tick(), Tick(100000));
    assert!(!board.is_halted());
    assert_eq!(
        board.halt_reason(),
        Some("DORMANT waiting for external input")
    );
    assert!(board.debug_summary().contains("PowerDown"));
    board.system.gpio.portd.set_host_input(4, 0);
    board.run_until(Tick(100001));
    assert_eq!(board.halt_reason(), None);
    assert_eq!(board.soc().wake_vector(), Some(1));
    assert_eq!(board.soc().next_sleep_deadline(), Some(Tick(116388)));
}

pub const DEFAULT_VARIANT: mimop::errata::ChipVariant = crate::errata::REGISTRY.default;
