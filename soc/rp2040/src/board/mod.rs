//! Shared execution and pin routing for RP boards.
use mimop::time::Tick;
mod state;
pub trait Wiring: Sized {
    const SIGNALS: &'static [(&'static str, u8)] = &[];
    const ID: &'static str;
    const STATE_ID: &'static str = Self::ID;
    const SCHEMA_VERSION: u32 = crate::state::RP2040_STATE_SCHEMA_VERSION;
    const LED: u8 = 25;
    const PIXEL: Option<mimop::components::ws2812::PixelConfig> = None;
    fn connect(_board: &mut Board<Self>) {}
    fn pin_by_name(name: &str) -> Option<u8> {
        mimop::board_io::default_pin_by_name(name).filter(|p| *p < 30)
    }
    const VBUS: Option<u8> = None;
    const SUPPLY: Option<mimop::definition::SupplyConfig<&'static str>> = None;
    /// Whether the board has a 3V3_EN pin.
    const REGULATOR_ENABLE: bool = false;
    const FLASH: mimop::components::spi_nor::FlashChip =
        mimop::components::spi_nor::FlashChip::winbond(2 << 20);
    const RGB: Option<[u8; 3]> = None;
}
impl<W: Wiring> Board<W> {
    pub fn configured(mut self, config: std::sync::Arc<mimop::definition::BoardConfig>) -> Self {
        self.config = Some(config);
        self.system.set_flash(self.flash_chip());
        self.connect_pixels();
        self.connect_supply();
        self
    }

    fn hold_pins(&self) -> &'static [mimop_rp_common::HoldPin] {
        use mimop_rp_common::HoldPin::{Enable, Run};
        let enable = self
            .config
            .as_ref()
            .map_or(W::REGULATOR_ENABLE, |c| c.regulator_enable);
        if enable { &[Run, Enable] } else { &[Run] }
    }

    /// The voltage of the board that the ADC measures: name, channel, divider and initial value.
    fn supply(&self) -> Option<(&str, u8, u8, Option<u32>)> {
        match &self.config {
            Some(c) => c
                .supply
                .as_ref()
                .map(|s| (s.name.as_str(), s.channel, s.divider, s.millivolts)),
            None => W::SUPPLY.map(|s| (s.name, s.channel, s.divider, s.millivolts)),
        }
    }

    fn supplies(&self) -> Vec<mimop::board_io::Supply> {
        self.supply()
            .map(|(name, channel, divider, _)| mimop::board_io::Supply {
                name: name.into(),
                channel,
                divider,
            })
            .into_iter()
            .collect()
    }

    /// The QSPI flash on the board.
    pub(super) fn flash_chip(&self) -> mimop::components::spi_nor::FlashChip {
        self.config
            .as_ref()
            .and_then(|c| c.flash)
            .unwrap_or(W::FLASH)
    }

    /// Applies what the board itself puts on pins.
    fn connect_supply(&mut self) {
        if let Some((_, channel, divider, Some(mv))) = self.supply() {
            let mv = (mv + u32::from(divider) / 2) / u32::from(divider);
            let mv = *self.host_adc[usize::from(channel)].get_or_insert(mv);
            self.system
                .periph
                .adc
                .set_channel_mv(usize::from(channel), mv);
        }
    }

    /// Solders the addressable LEDs of the board.
    fn connect_pixels(&mut self) {
        let config = self.config.as_ref().map_or(W::PIXEL, |c| c.pixel);
        let strips = &mut self.system.periph.strips;
        strips.set_board(config, crate::timer::SYS_CLK_HZ);
    }

    fn rgb(&self, n: usize) -> bool {
        let gpio = &self.system.resolved_gpio;
        self.config
            .as_ref()
            .map_or(W::RGB, |c| c.rgb())
            .is_some_and(|pins| gpio.pin_oe(pins[n]) && !gpio.pin_out(pins[n]))
    }
    pub fn led_red_on(&self) -> bool {
        self.rgb(0)
    }
    pub fn led_green_on(&self) -> bool {
        self.rgb(1)
    }
    pub fn led_blue_on(&self) -> bool {
        self.rgb(2)
    }
}
use crate::system::Rp2040System;
pub use mimop::board::{BoardMeta, PinFunction, PinMapping};
use mimop::components::gpio::compile::CompileError;
use mimop::components::gpio::graph::GpioWiring;
use mimop::components::gpio::runtime::{GpioComponents, RuntimeError};
use mimop::usb::UsbHost;

/// Error from circuit-related operations on Pico.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComponentError {
    /// No circuit is currently loaded.
    NoComponents,
    /// Circuit compilation failed.
    Compile(CompileError),
    /// Runtime operation failed on the loaded circuit.
    Runtime(RuntimeError),
}

impl From<CompileError> for ComponentError {
    fn from(e: CompileError) -> Self {
        ComponentError::Compile(e)
    }
}

impl From<RuntimeError> for ComponentError {
    fn from(e: RuntimeError) -> Self {
        ComponentError::Runtime(e)
    }
}

/// Raspberry Pi Pico board system.
///
/// Wraps `Rp2040System` with Pico-specific runtime state and behavior:
/// - LED observation via resolved GPIO25
/// - USB VBUS sense via GPIO24 board input injection
/// - BOOTSEL button state (stored, no SoC effect yet)
///
/// Uses explicit delegation (not `Deref`) to maintain board-level boundary.
/// `soc()` / `soc_mut()` provide escape hatches for direct SoC access.
pub struct Board<W: Wiring> {
    companion: Option<Box<mimop_rp_common::usb::Companion<125, Rp2040System>>>,
    wiring: std::marker::PhantomData<W>,
    config: Option<std::sync::Arc<mimop::definition::BoardConfig>>,
    system: Rp2040System,
    /// Pins wired to other boards, and until when their levels are known.
    wired: Option<(u32, Tick)>,
    bootsel_pressed: bool,
    circuit: Option<GpioComponents>,
    host_drive: mimop::board_io::GpioDrive,
    host_adc: [Option<u32>; 4],
    button_labels: Vec<(String, usize)>,
    firmware_fingerprint: Option<[u8; 32]>,
}

/// Default Pico silicon: RP2040 B2 in its sole QFN56 package.
/// B2 has been the production stepping since 2021; early Pico units shipped
/// B0/B1, selectable with `--revision`. Vendors do not publish per-unit stepping.
pub const DEFAULT_VARIANT: mimop_rp_common::errata::ChipVariant = crate::errata::REGISTRY.default;

impl<W: Wiring> Board<W> {
    fn step_usb_pair<R: Default>(&mut self, step: impl FnOnce(&mut Rp2040System) -> R) -> R {
        let Some(c) = self.companion.as_mut() else {
            return step(&mut self.system);
        };
        match c.step(&mut self.system, step) {
            Ok(value) => value,
            Err(msg) => {
                self.system.usb_pair_failed(msg);
                R::default()
            }
        }
    }
    /// SHA-256 of the exact firmware image bytes passed to the loader.
    pub fn firmware_fingerprint(&self) -> Option<[u8; 32]> {
        self.firmware_fingerprint
    }

    /// Record the firmware image provenance used in a saved-state header.
    pub fn set_firmware_fingerprint(&mut self, fingerprint: Option<[u8; 32]>) {
        self.firmware_fingerprint = fingerprint;
    }

    /// Construct this board with a selected RP2040 boot path.
    pub fn with_boot_mode(mode: crate::bootrom::BootMode) -> Result<Self, String> {
        let mut board = Self::new();
        board.system.set_boot_mode(mode)?;
        Ok(board)
    }

    pub fn with_errata(
        config: mimop_rp_common::errata::ErrataConfig,
    ) -> Result<Self, mimop_rp_common::errata::ErrataError> {
        Self::with_resolved(crate::errata::REGISTRY.configure(&config)?)
    }
    pub fn with_resolved(
        resolved: mimop::errata::ResolvedErrata,
    ) -> Result<Self, mimop::errata::ErrataError> {
        let mut system = Rp2040System::with_resolved(resolved)?;
        system.set_flash(W::FLASH);
        Ok(Self::from_soc(system))
    }
    pub fn new() -> Self {
        let mut board = Self {
            companion: None,
            wired: None,
            wiring: std::marker::PhantomData,
            config: None,
            system: Rp2040System::with_errata(mimop_rp_common::errata::ErrataConfig::new(
                DEFAULT_VARIANT,
            ))
            .expect("board default variant"),
            bootsel_pressed: false,
            circuit: None,
            host_drive: mimop::board_io::GpioDrive::default(),
            host_adc: [None; 4],
            firmware_fingerprint: None,
            button_labels: Vec::new(),
        };
        board.system.set_flash(W::FLASH);
        W::connect(&mut board);
        board.connect_pixels();
        board.connect_supply();
        board
    }

    /// Wrap an already-initialized `Rp2040System` in a Pico board profile.
    /// Used by CLI modes (BMP remote) that take ownership of the SoC
    /// temporarily and need to return it to a board wrapper afterwards.
    pub fn from_soc(system: Rp2040System) -> Self {
        let mut board = Self {
            companion: None,
            wired: None,
            wiring: std::marker::PhantomData,
            config: None,
            firmware_fingerprint: None,
            system,
            bootsel_pressed: false,
            circuit: None,
            host_drive: mimop::board_io::GpioDrive::default(),
            host_adc: [None; 4],
            button_labels: Vec::new(),
        };
        W::connect(&mut board);
        board.connect_pixels();
        board.connect_supply();
        board
    }

    /// Query LED state. On Pico, the LED is directly connected to GPIO25.
    /// Returns post-step observation (may be stale between steps).
    pub fn led_on(&self) -> bool {
        if let Some(c) = &self.config {
            let gpio = &self.system.resolved_gpio;
            return c.leds[0]
                .is_some_and(|(pin, low)| gpio.pin_oe(pin) && gpio.pin_out(pin) != low);
        }
        self.system.resolved_gpio.is_output_high(W::LED)
    }

    /// Query BOOTSEL button state.
    /// The state is propagated to the SoC's QSPI SS input.
    pub fn bootsel_pressed(&self) -> bool {
        self.bootsel_pressed
    }

    /// Whether VBUS sense (GPIO24) is currently asserted.
    pub fn usb_attached(&self) -> bool {
        self.system.cable_plugged()
    }

    /// Set the BOOTSEL button state on the SoC's QSPI SS input.
    pub fn set_bootsel(&mut self, pressed: bool) {
        self.bootsel_pressed = pressed;
        self.system.set_bootsel(pressed);
    }

    /// Set USB attach state. On Pico, VBUS sense is on GPIO24.
    /// Eagerly propagates to SoC via board GPIO input injection.
    pub fn set_usb_attached(&mut self, attached: bool) {
        self.system.set_cable(attached);
        let Some(pin) = self.config.as_ref().map_or(W::VBUS, |c| c.vbus) else {
            return;
        };
        let mask = 1u32 << pin;
        let value = if attached { mask } else { 0 };
        self.system.update_board_gpio_input(mask, value);
    }

    /// Load an external circuit from a graph definition.
    ///
    /// Compiles the graph, sets circuit GPIO input from button states,
    /// and synchronizes LED states from current SoC pin levels.
    ///
    /// On success, replaces any previously loaded circuit.
    /// On failure, the previous circuit (if any) is preserved.
    pub fn load_components(&mut self, graph: &GpioWiring) -> Result<(), ComponentError> {
        let mut circuit = GpioComponents::new(graph)?;
        let input = circuit.compute_gpio_input();
        self.system.set_circuit_gpio_input(input);
        circuit.propagate_output(u64::from(self.system.pin_levels()));
        self.button_labels = graph
            .components
            .iter()
            .enumerate()
            .filter(|(_, d)| {
                d.component_type == mimop::components::gpio::component::ComponentType::PushButton
            })
            .map(|(i, d)| (d.label.clone(), i))
            .collect();
        self.circuit = Some(circuit);
        Ok(())
    }

    /// Unload the current external circuit, resetting circuit GPIO input to 0.
    pub fn unload_components(&mut self) {
        self.circuit = None;
        self.button_labels.clear();
        self.system.set_circuit_gpio_input(0);
    }

    /// Press a button in the external circuit.
    ///
    /// Updates the button state and immediately propagates to SoC GPIO input.
    /// LED observer states are updated on the next `step_one()` call.
    pub fn press_button(&mut self, component_index: usize) -> Result<(), ComponentError> {
        let circuit = self.circuit.as_mut().ok_or(ComponentError::NoComponents)?;
        circuit.set_button(component_index, true)?;
        self.system
            .set_circuit_gpio_input(circuit.compute_gpio_input());
        Ok(())
    }

    /// Release a button in the external circuit.
    ///
    /// Updates the button state and immediately propagates to SoC GPIO input.
    /// LED observer states are updated on the next `step_one()` call.
    pub fn release_button(&mut self, component_index: usize) -> Result<(), ComponentError> {
        let circuit = self.circuit.as_mut().ok_or(ComponentError::NoComponents)?;
        circuit.set_button(component_index, false)?;
        self.system
            .set_circuit_gpio_input(circuit.compute_gpio_input());
        Ok(())
    }

    /// Read-only access to the external circuit, if loaded.
    pub fn components(&self) -> Option<&GpioComponents> {
        self.circuit.as_ref()
    }

    /// Read-only access to the underlying SoC system.
    pub fn soc(&self) -> &Rp2040System {
        &self.system
    }

    /// Mutable access to the underlying SoC system.
    /// Escape hatch: board state consistency is the caller's responsibility.
    pub fn soc_mut(&mut self) -> &mut Rp2040System {
        &mut self.system
    }

    pub fn load_elf(
        &mut self,
        elf_data: &[u8],
    ) -> Result<crate::elf::ElfLoadResult, crate::elf::ElfError> {
        self.system.load_elf(elf_data).inspect(|_| {
            self.firmware_fingerprint = Some(mimop::state::firmware_fingerprint(elf_data))
        })
    }

    pub fn step_one(&mut self) -> Option<Tick> {
        let tick = self.step_usb_pair(Rp2040System::step_one);
        if let Some(circuit) = &mut self.circuit {
            circuit.propagate_output(u64::from(self.system.pin_levels()));
        }
        tick
    }

    pub fn run_until(&mut self, limit: Tick) {
        // Fast path: no circuit to propagate — run the tight SoC loop
        // without per-step circuit checks and Option construction.
        if let Some((pins, known)) = self.wired {
            self.system.run_ahead(limit, pins, known);
            return;
        }
        if self.circuit.is_none() && self.companion.is_none() {
            self.system.run_until_time(limit);
            return;
        }
        while self.system.time() < limit && !self.system.is_halted() {
            if self.step_one().is_none() {
                break;
            }
        }
    }

    pub fn run_until_with<F>(&mut self, limit: Tick, mut observer: F)
    where
        F: FnMut(&Self),
    {
        while self.system.time() < limit && !self.system.is_halted() {
            if self.step_one().is_none() {
                break;
            }
            observer(self);
        }
    }

    pub fn is_halted(&self) -> bool {
        self.system.is_halted()
    }

    pub fn halt_reason(&self) -> Option<&str> {
        self.system.halt_reason()
    }

    /// Replaces the whole host drive word; board and circuit inputs remain
    /// separate OR-merged layers.
    pub fn set_gpio_input(&mut self, value: u32) {
        self.host_drive = mimop::board_io::GpioDrive {
            drive: (1u64 << 30) - 1,
            level: u64::from(value) & ((1u64 << 30) - 1),
        };
        self.system.set_gpio_input(value);
    }
}

impl<W: Wiring> Default for Board<W> {
    fn default() -> Self {
        Self::new()
    }
}

impl<W: Wiring> mimop::board::BoardDebug for Board<W> {
    fn profile(&self) -> mimop::board::Profile<'_> {
        mimop::board::Profile::Counters(&self.system.profile)
    }
    fn cpu_registers(&self) -> Box<dyn mimop::board::Registers> {
        self.system.cpu_registers()
    }
    fn read_memory(&self, addr: u64, width: mimop::assert_dsl::MemWidth) -> Option<u64> {
        self.system.read_memory_u64(addr, width)
    }
}
impl<W: Wiring> mimop::board::Board for Board<W> {
    fn load_elf(&mut self, data: &[u8]) -> Result<mimop::board::LoadResult, String> {
        let result = self.system.load_elf(data).map_err(|e| format!("{e:?}"))?;
        self.firmware_fingerprint = Some(mimop::state::firmware_fingerprint(data));
        Ok(mimop::board::LoadResult {
            segments_loaded: result.segments_loaded,
            bytes_loaded: result.bytes_loaded,
            entry_point: result.entry_point,
        })
    }

    fn load_firmware(&mut self, data: &[u8]) -> Result<mimop::board::LoadResult, String> {
        if !mimop_rp_common::usb::uf2::is_uf2(data) {
            return mimop::board::Board::load_elf(self, data);
        }
        let result = self.system.load_uf2(data)?;
        self.firmware_fingerprint = Some(mimop::state::firmware_fingerprint(data));
        Ok(result)
    }

    fn step_one(&mut self) -> bool {
        Self::step_one(self).is_some()
    }

    fn step_one_observed(
        &mut self,
        obs: &mut dyn mimop::exec_observe::ExecObserver,
    ) -> Result<bool, String> {
        let tick = self.step_usb_pair(|sys| sys.step_one_observed(obs));
        if let Some(circuit) = &mut self.circuit {
            circuit.propagate_output(u64::from(self.system.pin_levels()));
        }
        Ok(tick.is_some())
    }

    fn run_until(&mut self, limit: Tick) {
        Self::run_until(self, limit);
    }

    fn is_halted(&self) -> bool {
        Self::is_halted(self)
    }

    fn halt_reason(&self) -> Option<&str> {
        Self::halt_reason(self)
    }

    fn set_fault_policy(&mut self, policy: mimop::board::FaultPolicy) -> Result<(), String> {
        self.system.set_fault_policy(policy);
        Ok(())
    }

    fn fault_policy(&self) -> Option<mimop::board::FaultPolicy> {
        Some(self.system.fault_policy())
    }

    fn set_mmio_policy(&mut self, policy: mimop::board::MmioPolicy) -> Result<(), String> {
        self.system.set_mmio_policy(policy);
        Ok(())
    }

    fn mmio_policy(&self) -> Option<mimop::board::MmioPolicy> {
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

    fn lockup_report(&self) -> Option<mimop::board::LockupReport> {
        self.system.lockup_report()
    }

    fn current_tick(&self) -> Tick {
        self.system.time()
    }

    fn sys_clk_hz(&self) -> u64 {
        125_000_000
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
        self.config.as_ref().map_or(W::STATE_ID, |c| c.state_id)
    }
    fn board_name(&self) -> &'static str {
        // Must match the selector string in WebSystem::create.
        self.config.as_ref().map_or(W::ID, |c| c.id)
    }

    fn rtt_capability(&mut self) -> Option<mimop::rtt_poller::RttCapability<'_>> {
        // Scan window + accessor advertised together.
        // RP2040 SRAM: 264 KB at 0x2000_0000 (datasheet §2.1);
        // `Rp2040System` implements RttMemory via the DebugTarget blanket impl.
        Some(mimop::rtt_poller::RttCapability {
            scan_range: mimop::rtt_poller::RttScanRange::rp2040(),
            memory: &mut self.system,
        })
    }
}

impl<W: Wiring> UsbHost for Board<W> {
    fn bus_event(&mut self, event: mimop::usb::BusEvent) -> Result<(), &'static str> {
        self.system.bus_event(event)
    }
    fn submit(&mut self, transfer: mimop::usb::Transfer) -> Result<(), &'static str> {
        self.system.submit(transfer)?;
        Ok(())
    }
    fn result(&mut self) -> Option<Result<Vec<u8>, mimop::usb::Status>> {
        self.system.result()
    }
    fn configurations(&self) -> &[Vec<u8>] {
        self.system.configurations()
    }
    fn cable_plugged(&self) -> bool {
        self.usb_attached()
    }
    fn set_cable(&mut self, plugged: bool) {
        self.set_usb_attached(plugged);
    }
    fn send_capacity(&self) -> usize {
        self.system.send_capacity()
    }
    fn send(&mut self, bytes: &[u8]) -> usize {
        self.system.send(bytes)
    }
    fn receive(&mut self) -> Vec<u8> {
        self.system.receive()
    }
    fn set_dtr(&mut self, high: bool) {
        self.system.set_dtr(high);
    }
    fn status(&self) -> mimop::usb::Status {
        self.system.status()
    }
    fn extra_functions(&self) -> u8 {
        self.system.extra_functions()
    }
}

/// RP2040 inputs are OR-merged with board and circuit layers: low cannot
/// override another high layer, and release samples low without a pull model.
/// Duplicate circuit button labels resolve to the first component in graph order.
impl<W: Wiring> mimop::board_io::BoardInput for Board<W> {
    fn push_uart_rx(&mut self, index: u8, byte: u8) {
        if self.system.uart_stopped(index) {
            if index == 0 {
                self.system.periph.uart0.missed_rx();
            } else {
                self.system.periph.uart1.missed_rx();
            }
            return;
        }
        match index {
            0 => self.system.periph.uart0.inject_rx(byte),
            1 => self.system.periph.uart1.inject_rx(byte),
            _ => {}
        }
    }

    fn push_uart_rx_paced(&mut self, index: u8, byte: u8) -> mimop::board::UartRxAccept {
        self.system.push_uart_rx_paced(index, byte)
    }
    fn push_uart_rx_paced_error(
        &mut self,
        index: u8,
        byte: u8,
        error: mimop::fault::UartLineError,
    ) -> mimop::board::UartRxAccept {
        self.system.push_uart_rx_paced_error(index, byte, error)
    }

    fn set_uart_rx_baud_override(&mut self, index: u8, baud: Option<u32>) {
        self.system.set_uart_rx_baud_override(index, baud);
    }

    fn bus_component_support(&self) -> bool {
        true
    }
    fn attach_strip(
        &mut self,
        pin: u8,
        strip: mimop::components::ws2812::Strip,
    ) -> Result<(), mimop::board_io::InputError> {
        if pin >= 30 || !strip.uses_clock(crate::timer::SYS_CLK_HZ) {
            return Err(mimop::board_io::InputError::InvalidArgument(
                "invalid WS2812 wiring".into(),
            ));
        }
        let strips = &mut self.system.periph.strips;
        strips
            .attach(pin, strip)
            .map_err(mimop::board_io::InputError::InvalidArgument)
    }
    fn attach_bus_component(
        &mut self,
        spec: &mimop::bus_component::BusComponentSpec,
    ) -> Result<usize, mimop::board_io::InputError> {
        self.system
            .periph
            .attach_bus_component(spec)
            .map_err(mimop::board_io::InputError::InvalidArgument)
    }

    fn spi_transfer(
        &mut self,
        x: mimop::board_io::SpiTransfer,
    ) -> Result<(), mimop::board_io::InputError> {
        let p = &mut self.system.periph;
        p.spi_bus
            .input(p.sys_clock.time(self.system.current_tick.0), x)?;

        p.refresh_spi_due();
        Ok(())
    }
    fn take_spi_result(&mut self) -> Option<mimop::board_io::SpiResult> {
        self.system.periph.spi_bus.result()
    }

    fn i2c_transfer(
        &mut self,
        x: mimop::board_io::I2cTransfer,
    ) -> Result<(), mimop::board_io::InputError> {
        let hz = self.system.periph.sys_clock.hz() as u32;
        self.system
            .periph
            .i2c_bus
            .input(self.system.current_tick.0, hz, x)
    }
    fn take_i2c_result(&mut self) -> Option<mimop::board_io::I2cResult> {
        self.system.periph.i2c_bus.result()
    }

    fn usb_peer(&mut self, spec: &str, bytes: &[u8]) -> Result<(), mimop::board_io::InputError> {
        use mimop::board_io::InputError::InvalidArgument;
        if spec == "board" && bytes.len() <= 4194304 {
            let mut device = Self::new();
            mimop::board::Board::load_elf(&mut device, bytes).map_err(InvalidArgument)?;
            let c = mimop_rp_common::usb::Companion::new(&mut self.system, device.system)
                .map_err(|e| InvalidArgument(e.into()))?;
            self.companion = Some(Box::new(c));
            return Ok(());
        }
        if spec == "detach"
            && bytes.is_empty()
            && let Some(c) = self.companion.take()
        {
            c.detach(&mut self.system);
            return Ok(());
        }
        self.system
            .usb_peer_input(spec, bytes)
            .map_err(mimop::board_io::InputError::InvalidArgument)
    }
    fn usb_peer_state(&self) -> Option<mimop::usb::link::PeerState> {
        self.companion.as_ref().map_or_else(
            || self.system.usb_peer_state(),
            |c| c.device.usb_peer_state(),
        )
    }
    fn usb(&mut self) -> Option<&mut dyn mimop::usb::UsbHost> {
        if self.config.as_ref().map_or(W::VBUS, |c| c.vbus).is_some() {
            Some(self)
        } else {
            Some(&mut self.system)
        }
    }
    fn fault_capabilities(&self) -> mimop::fault::FaultCapabilities {
        use mimop::fault::UartLineError::{Break, Framing, Parity};
        mimop::fault::FaultCapabilities {
            registers: vec![
                (0, mimop::fault::arm_register_names()),
                (1, mimop::fault::arm_register_names()),
            ],
            flash: vec![mimop::fault::MemRegion {
                name: "FLASH".into(),
                base: 0x1000_0000,
                len: self.system.bus.flash().size() as u64,
            }],
            sram: vec![mimop::fault::MemRegion {
                name: "SRAM".into(),
                base: Rp2040System::SRAM_FAULT_BASE,
                len: Rp2040System::SRAM_FAULT_LEN,
            }],
            uart_rx_errors: vec![
                (0, vec![Framing, Parity, Break]),
                (1, vec![Framing, Parity, Break]),
            ],
            watchdog_reset: true,
            dma_channels: 12,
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
            mimop::fault::Fault::SramXor { addr, xor } => self.system.inject_sram_xor(*addr, *xor),
            mimop::fault::Fault::WatchdogReset => {
                self.system.inject_watchdog_reset();
                if let Some(circuit) = &mut self.circuit {
                    circuit.propagate_output(u64::from(self.system.pin_levels()));
                }
                Ok(())
            }
            mimop::fault::Fault::DmaBusError { channel, kind } => {
                self.system.dma.inject_bus_error(*channel, *kind)
            }
            _ => Err(mimop::board_io::InputError::Unsupported(
                fault.kind_name().into(),
            )),
        }
    }

    fn held_pins(&self) -> Vec<&'static str> {
        self.hold_pins()
            .iter()
            .filter(|pin| self.system.held(**pin))
            .map(|pin| pin.button())
            .collect()
    }
    fn boot_drive(&self) -> Option<&'static str> {
        self.system.boot_drive()
    }
    fn copy_to_boot_drive(&mut self, uf2: &[u8]) -> Result<(), mimop::board_io::InputError> {
        self.system
            .copy_to_boot_drive(uf2)
            .map_err(mimop::board_io::InputError::InvalidArgument)?;
        self.firmware_fingerprint = Some(mimop::state::firmware_fingerprint(uf2));
        Ok(())
    }
    fn input_capabilities(&self) -> mimop::board_io::InputCapabilities {
        mimop::board_io::InputCapabilities {
            gpio_drive_mask: (1u64 << 30) - 1,
            gpio_drive_upper: 0,
            buttons: std::iter::once("bootsel")
                .chain(self.hold_pins().iter().map(|pin| pin.button()))
                .map(str::to_string)
                .chain(self.config.iter().flat_map(|c| c.button_names()))
                .chain(self.button_labels.iter().map(|(label, _)| label.clone()))
                .collect(),
            adc_channels: 0b1111,
            paced_uart_ports: 0b11,
            ethernet: false,
            usb: true,
            can: 0,
            reset: true,
            supplies: self.supplies(),
        }
    }
    fn reset(&mut self) -> Result<(), mimop::board_io::InputError> {
        self.system.run_pin_reset();
        if let Some(circuit) = &mut self.circuit {
            circuit.propagate_output(u64::from(self.system.pin_levels()));
        }
        Ok(())
    }
    fn drive_gpio(
        &mut self,
        pin: u8,
        level: Option<bool>,
    ) -> Result<(), mimop::board_io::InputError> {
        self.drive_gpio_at(pin, level, self.system.time())
    }
    fn run_ahead(&mut self, pins: u64, known_until: Tick) -> bool {
        // A circuit and a USB device are stepped together with the board.
        let alone = self.circuit.is_none() && self.companion.is_none();
        self.wired = (alone && pins != 0).then_some((pins as u32, known_until));
        alone
    }
    fn drive_gpio_at(
        &mut self,
        pin: u8,
        level: Option<bool>,
        at: Tick,
    ) -> Result<(), mimop::board_io::InputError> {
        if pin >= 30 {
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
        let (mask, level) = (self.host_drive.drive as u32, self.host_drive.level as u32);
        self.system.set_gpio_drive_at(mask, level, at);
        Ok(())
    }
    fn set_button(&mut self, name: &str, pressed: bool) -> Result<(), mimop::board_io::InputError> {
        if let Some((pin, level)) = self
            .config
            .as_ref()
            .and_then(|c| c.button_drive(name, pressed))
        {
            return self.drive_gpio(pin, level);
        }
        if let Some(hold) = mimop_rp_common::HoldPin::from_button(name)
            && self.hold_pins().contains(&hold)
        {
            self.system.hold(hold, pressed);
            return Ok(());
        }
        if name.eq_ignore_ascii_case("bootsel") {
            self.set_bootsel(pressed);
            return Ok(());
        }
        if let Some((_, index)) = self.button_labels.iter().find(|(label, _)| label == name) {
            let result = if pressed {
                self.press_button(*index)
            } else {
                self.release_button(*index)
            };
            return result
                .map_err(|e| mimop::board_io::InputError::InvalidArgument(format!("{e:?}")));
        }
        Err(mimop::board_io::InputError::InvalidArgument(format!(
            "button {name}"
        )))
    }
    fn set_adc_voltage(
        &mut self,
        channel: u8,
        volts: f64,
    ) -> Result<(), mimop::board_io::InputError> {
        if channel > 3 || !volts.is_finite() || volts < 0.0 || volts > u32::MAX as f64 / 1000.0 {
            return Err(mimop::board_io::InputError::InvalidArgument(format!(
                "ADC {channel} voltage {volts}"
            )));
        }
        let mv = (volts * 1000.0 + 0.5) as u32;
        self.system.periph.adc.set_channel_mv(channel as usize, mv);
        self.host_adc[channel as usize] = Some(mv);
        Ok(())
    }
}

impl<W: Wiring> mimop::board_io::BoardSignals for Board<W> {
    fn drain_uart_tx(&mut self, index: u8) -> Vec<u8> {
        match index {
            0 => self.system.periph.uart0.drain_tx(),
            1 => self.system.periph.uart1.drain_tx(),
            _ => Vec::new(),
        }
    }
    fn led_states(&self) -> mimop::board::LedStates {
        use mimop::board::LedStates;
        if self.config.as_ref().is_some_and(|c| c.leds[0].is_none()) {
            return LedStates::None;
        }
        if self.config.as_ref().map_or(W::RGB, |c| c.rgb()).is_some() {
            LedStates::Rgb {
                red: self.led_red_on(),
                green: self.led_green_on(),
                blue: self.led_blue_on(),
            }
        } else {
            LedStates::Single { on: self.led_on() }
        }
    }
    fn gpio_output_state(&self) -> mimop::board::GpioSnapshot {
        mimop::board::GpioSnapshot::<u32> {
            output: self.system.resolved_gpio.out(),
            output_enable: self.system.resolved_gpio.oe(),
            pin_count: 30,
        }
        .into()
    }
    fn pad_drive(&self, pin: u8) -> mimop::board_io::PadDrive {
        let state = self.gpio_output_state();
        let periph = &self.system.periph;
        periph.io_bank0.pad_drive(
            pin,
            state.output,
            state.output_enable,
            self.system.time().0,
            [&periph.uart0, &periph.uart1],
        )
    }
    fn pin_functions(&self, pin: u8) -> Vec<mimop::board_io::PinFunction> {
        if pin >= 30 {
            return Vec::new();
        }
        mimop_rp_common::pin_functions::names(mimop_rp_common::pin_functions::rp2040(pin))
    }
    fn selected_pin_functions(&self, pin: u8) -> u32 {
        if pin >= 30 {
            return 0;
        }
        let functions = mimop_rp_common::pin_functions::rp2040(pin);
        mimop_rp_common::pin_functions::selected(
            &functions,
            self.system.periph.io_bank0.funcsel(pin.into()),
        )
    }
    fn strip_frame(&self) -> Option<mimop::board_io::Framebuffer<'_>> {
        self.system.periph.strips.frame(self.system.time().0)
    }
    fn board_pixels(&self) -> Option<mimop::board_io::Framebuffer<'_>> {
        self.system.periph.strips.board_frame(self.system.time().0)
    }
    fn framebuffer(&self) -> Option<mimop::board_io::Framebuffer<'_>> {
        self.system.periph.spi_bus.framebuffer()
    }
    fn bus_components(&self) -> Vec<mimop::bus_component::BusComponentInfo> {
        self.system
            .periph
            .i2c_bus
            .component_info(&self.system.periph.spi_bus)
    }

    fn gpio_pad_levels(&self) -> Option<u64> {
        Some(u64::from(self.system.pin_levels()))
    }
    fn external_gpio_drive(&self) -> mimop::board_io::GpioDrive {
        self.host_drive
    }
    fn host_adc_millivolts(&self, channel: u8) -> Option<u32> {
        self.host_adc.get(channel as usize).copied().flatten()
    }
    fn uart_tx_line_config(&self, port: u8) -> Option<mimop::board_io::UartLineConfig> {
        match port {
            0 => self.system.periph.uart0.tx_line_config(),
            1 => self.system.periph.uart1.tx_line_config(),
            _ => None,
        }
    }
    fn uart_rx_line_config(&self, port: u8) -> Option<mimop::board_io::UartLineConfig> {
        match port {
            0 => self.system.periph.uart0.rx_line_config(),
            1 => self.system.periph.uart1.rx_line_config(),
            _ => None,
        }
    }
    fn pin_label(&self, pin: u8) -> String {
        self.config
            .as_ref()
            .map_or_else(|| format!("gpio{pin}"), |c| c.label(pin))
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
                .or_else(|| mimop::board_io::default_pin_by_name(name).filter(|p| *p < 30));
        }
        W::pin_by_name(name)
    }
}

impl<W: Wiring> mimop::rtt_poller::RttMemory for Board<W> {
    fn read_memory(&self, addr: u32, buf: &mut [u8]) -> usize {
        mimop::rtt_poller::RttMemory::read_memory(self.soc(), addr, buf)
    }
    fn write_memory(&mut self, addr: u32, data: &[u8]) -> usize {
        mimop::rtt_poller::RttMemory::write_memory(self.soc_mut(), addr, data)
    }
}
impl<W: Wiring> mimop::semihosting::SemihostTarget for Board<W> {
    fn semihost_pending(&self) -> Option<mimop::debug::CoreId> {
        mimop::semihosting::SemihostTarget::semihost_pending(self.soc())
    }
    fn semihost_args(&self, core: mimop::debug::CoreId) -> (u32, u32) {
        mimop::semihosting::SemihostTarget::semihost_args(self.soc(), core)
    }
    fn semihost_complete(&mut self, core: mimop::debug::CoreId, r0: u32) {
        mimop::semihosting::SemihostTarget::semihost_complete(self.soc_mut(), core, r0);
    }
}

impl<W: Wiring> mimop::components::spi_target::SpiHost for Board<W> {
    fn attach_spi(
        &mut self,
        target: Box<dyn mimop::components::spi_target::SpiTarget>,
    ) -> Result<usize, String> {
        self.soc_mut().periph.attach_spi_target(target)
    }
}

impl<W: Wiring> mimop::components::i2c_target::I2cHost for Board<W> {
    fn attach_i2c(
        &mut self,
        target: Box<dyn mimop::components::i2c_target::I2cTarget>,
    ) -> Result<usize, String> {
        self.soc_mut().periph.attach_i2c_target(target)
    }
}

impl<W: Wiring> mimop_rp_common::usb::Participant<125> for Board<W> {
    fn link(&mut self) -> &mut mimop_rp_common::usb::Link<125> {
        self.system.link()
    }
    fn schedule_link(&mut self) {
        self.system.schedule_link();
    }
    fn time(&self) -> u64 {
        self.system.time().0
    }
    fn cycles(&self) -> u64 {
        self.system.current_tick.0
    }
    fn step_tick(&mut self) {
        mimop::board::Board::step_one(self);
    }
}
