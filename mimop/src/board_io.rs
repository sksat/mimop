use crate::bus_component::{BusComponentInfo, BusComponentSpec};
use crate::fault::{Fault, FaultCapabilities};
use crate::time::Tick;
use std::fmt;

/// One board-held host stimulus layer, independent of circuit and fixed wiring.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GpioDrive {
    /// Pins for which the host specifies a level.
    pub drive: u64,
    /// High pins within the host-driven mask.
    pub level: u64,
}

/// What a chip applies to one of its pads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PadDrive {
    #[default]
    Floating,
    PullUp,
    PullDown,
    Low,
    High,
}
impl PadDrive {
    pub const fn output(high: bool) -> Self {
        if high { Self::High } else { Self::Low }
    }
    pub const fn is_output(self) -> bool {
        matches!(self, Self::Low | Self::High)
    }
}

/// Inputs a board can apply truthfully through its current SoC model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputCapabilities {
    /// SoC pins that accept host GPIO drive.
    pub gpio_drive_mask: u64,
    /// Host drive for linear GPIOs 64 through 127.
    pub gpio_drive_upper: u64,
    /// Button names accepted by `set_button`, in component order.
    pub buttons: Vec<String>,
    /// Bitmask of voltage-injectable ADC channels.
    pub adc_channels: u32,
    /// Bitmask of UART ports accepting paced RX.
    pub paced_uart_ports: u8,
    /// Host warm reset drives the board's RUN/RESET pin when its SoC has a reset contract.
    pub reset: bool,
    pub ethernet: bool,
    pub usb: bool,
    /// Number of CAN controllers.
    pub can: u8,
    /// Voltages of the board that an ADC channel measures through a divider.
    pub supplies: Vec<Supply>,
}
/// A voltage of the board, such as VSYS, and how the ADC sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supply {
    pub name: String,
    pub channel: u8,
    pub divider: u8,
}
impl InputCapabilities {
    pub fn supply(&self, name: &str) -> Option<&Supply> {
        self.supplies
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(name))
    }
    pub fn can_drive(&self, pin: u8) -> bool {
        match pin {
            0..64 => self.gpio_drive_mask & (1 << pin) != 0,
            64..128 => self.gpio_drive_upper & (1 << (pin - 64)) != 0,
            _ => false,
        }
    }
}

/// A stimulus the board cannot represent or a malformed argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputError {
    Unsupported(String),
    InvalidArgument(String),
}
impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported(s) => write!(f, "unsupported: {s}"),
            Self::InvalidArgument(s) => write!(f, "invalid argument: {s}"),
        }
    }
}
impl std::error::Error for InputError {}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpiTransfer {
    pub bus: u8,
    pub words: Vec<u16>,
    pub hz: u32,
}
impl SpiTransfer {
    pub fn validate(&self) -> Result<(), InputError> {
        if self.hz == 0 || self.words.is_empty() || self.bus > 6 {
            return Err(InputError::InvalidArgument(
                "invalid SPI bus, word count or clock".into(),
            ));
        }
        Ok(())
    }
}
#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SpiResult {
    pub bus: u8,
    /// None denotes an undriven response or transmit underrun.
    pub words: Vec<Option<u16>>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct I2cTransfer {
    pub bus: u8,
    pub address: u8,
    #[serde(default)]
    pub write: Vec<u8>,
    #[serde(default)]
    pub read: u32,
    #[serde(default)]
    pub restart: bool,
    pub hz: u32,
}
impl I2cTransfer {
    pub fn validate(&self) -> Result<(), InputError> {
        if self.hz == 0 {
            return Err(InputError::InvalidArgument("I2C zero Hz".into()));
        }
        if self.address == 0 && self.read != 0 {
            return Err(InputError::Unsupported("I2C general call".into()));
        }
        if self.address >= 128 {
            return Err(InputError::Unsupported("I2C 10-bit addressing".into()));
        }
        Ok(())
    }
}
#[derive(Default, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct I2cResult {
    pub bus: u8,
    /// Target responses in address and write order.
    pub acks: Vec<bool>,
    pub bytes: Vec<u8>,
}

/// Logical RGB888 pixels in row order. A dark panel retains its GRAM.
pub struct Framebuffer<'a> {
    pub width: u16,
    pub height: u16,
    pub rgb888: &'a [u8],
    pub display_on: bool,
    pub backlight: bool,
    pub frame_counter: u64,
}

/// Host stimuli applied at the current virtual tick and visible to the next instruction.
pub trait BoardInput {
    /// Inject a byte into UART RX. `index` selects the port (same as `drain_uart_tx`).
    ///
    /// The byte lands in the RX FIFO immediately and is visible to the very
    /// next firmware read. This is the deterministic, timing-free path used
    /// by fixtures and unit tests. Interactive hosts (web worker, CLI
    /// terminal) should prefer [`Self::push_uart_rx_paced`].
    fn push_uart_rx(&mut self, _index: u8, _byte: u8) {}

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
    /// [`crate::board::Board::load_elf`] is **board-dependent**: the RP2350 boards
    /// and Arduino UNO replace the whole SoC there (so the override is
    /// lost), while the RP2040 boards load into the existing one (so it
    /// persists). The web bridge reconstructs for every board. Rather than
    /// rely on which side a board falls on, **set the override after
    /// loading firmware, not before.**
    fn set_uart_rx_baud_override(&mut self, _index: u8, _baud: Option<u32>) {}

    /// The pins that stop the chip, such as `run`, and that are low now. They are buttons of
    /// [`InputCapabilities`].
    fn held_pins(&self) -> Vec<&'static str> {
        Vec::new()
    }

    /// The name of the USB drive that takes UF2 files, while the boot ROM shows it.
    fn boot_drive(&self) -> Option<&'static str> {
        None
    }

    /// Copies a UF2 file to the [boot drive](Self::boot_drive). The board then restarts.
    fn copy_to_boot_drive(&mut self, _uf2: &[u8]) -> Result<(), InputError> {
        Err(InputError::Unsupported("boot drive".into()))
    }

    fn button_gpio_mask(&self) -> u64 {
        0
    }

    fn spi_transfer(&mut self, _transfer: SpiTransfer) -> Result<(), InputError> {
        Err(InputError::Unsupported("SPI master input".into()))
    }
    fn take_spi_result(&mut self) -> Option<SpiResult> {
        None
    }

    fn i2c_transfer(&mut self, _transfer: I2cTransfer) -> Result<(), InputError> {
        Err(InputError::Unsupported("I2C master input".into()))
    }
    fn take_i2c_result(&mut self) -> Option<I2cResult> {
        None
    }

    fn usb_peer(&mut self, _spec: &str, _bytes: &[u8]) -> Result<(), InputError> {
        Err(InputError::Unsupported("firmware USB host port".into()))
    }
    fn usb_peer_state(&self) -> Option<crate::usb::link::PeerState> {
        None
    }
    fn can(&mut self) -> Option<&mut dyn crate::can::CanHost> {
        None
    }
    fn usb(&mut self) -> Option<&mut dyn crate::usb::UsbHost> {
        None
    }
    /// The Ethernet connector, on boards that have one.
    fn ethernet(&mut self) -> Option<&mut dyn crate::ethernet::EthernetHost> {
        None
    }
    fn attach_memory(
        &mut self,
        _spec: &crate::components::component::MemorySpec,
    ) -> Result<(), InputError> {
        Err(InputError::Unsupported(
            "external memory on this package".into(),
        ))
    }
    fn attach_strip(
        &mut self,
        _pin: u8,
        _strip: crate::components::ws2812::Strip,
    ) -> Result<(), InputError> {
        Err(InputError::Unsupported("WS2812".into()))
    }
    /// Whether `attach_bus_component` is supported.
    fn bus_component_support(&self) -> bool {
        false
    }
    fn attach_bus_component(&mut self, _spec: &BusComponentSpec) -> Result<usize, InputError> {
        Err(InputError::Unsupported("SPI/I2C components".into()))
    }

    fn fault_capabilities(&self) -> FaultCapabilities {
        FaultCapabilities::default()
    }
    fn inject_fault(&mut self, fault: &Fault) -> Result<(), InputError> {
        Err(InputError::Unsupported(fault.kind_name().into()))
    }
    fn input_capabilities(&self) -> InputCapabilities {
        InputCapabilities::default()
    }
    fn drive_gpio(&mut self, _pin: u8, _level: Option<bool>) -> Result<(), InputError> {
        Err(InputError::Unsupported("GPIO drive".into()))
    }
    /// Say which pins are wired to other boards and that their levels are final before
    /// `known_until`, which is in the future. Whether [`Board::run_until`] may then pass that
    /// tick. It returns early when what the board does to one of these pins changes, and before
    /// it does anything that depends on a level it does not know yet. This holds until the next
    /// call, which may name no pins.
    ///
    /// [`Board::run_until`]: crate::board::Board::run_until
    fn run_ahead(&mut self, _pins: u64, _known_until: Tick) -> bool {
        false
    }
    /// Change what drives a pin from `_at` on, which is past for a board that ran ahead.
    fn drive_gpio_at(&mut self, pin: u8, level: Option<bool>, _at: Tick) -> Result<(), InputError> {
        self.drive_gpio(pin, level)
    }
    fn set_button(&mut self, _name: &str, _pressed: bool) -> Result<(), InputError> {
        Err(InputError::Unsupported("button".into()))
    }
    fn set_temperature(&mut self, _celsius: f64) -> Result<(), InputError> {
        Err(InputError::Unsupported("die temperature".into()))
    }
    fn set_adc_voltage(&mut self, _channel: u8, _volts: f64) -> Result<(), InputError> {
        Err(InputError::Unsupported("ADC".into()))
    }
    /// Drive the board's RUN/RESET pin at this boundary; unsupported without a SoC reset contract.
    fn reset(&mut self) -> Result<(), InputError> {
        Err(InputError::Unsupported("reset".into()))
    }
}

/// UART wire timing and framing as programmed by firmware.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UartLineConfig {
    /// Exact bit time in system ticks: numerator / denominator.
    pub bit_ticks_num: u64,
    pub bit_ticks_den: u64,
    /// Data width programmed in the peripheral.
    pub data_bits: u8,
    pub parity: UartParity,
    pub stop_bits: u8,
}
/// UART parity of one programmed frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UartParity {
    None,
    Even,
    Odd,
}

/// Resolve a SoC GPIO number without board specific header aliases.
pub fn default_pin_by_name(name: &str) -> Option<u8> {
    let n = name.trim().to_ascii_lowercase();
    let digits = n
        .strip_prefix("gpio_")
        .or_else(|| n.strip_prefix("gpio"))
        .or_else(|| n.strip_prefix("gp"))
        .or_else(|| n.strip_prefix('p'))
        .unwrap_or(&n);
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

use crate::board::{GpioSnapshot, LedStates, UartRxAccept};

/// One setting of a pin's multiplexer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinFunction {
    /// Signals this setting connects. Some multiplexers share one setting
    /// between several peripherals.
    pub signals: Vec<std::borrow::Cow<'static, str>>,
}
impl PinFunction {
    pub fn new<S: Into<std::borrow::Cow<'static, str>>>(
        signals: impl IntoIterator<Item = S>,
    ) -> Self {
        Self {
            signals: signals.into_iter().map(Into::into).collect(),
        }
    }
}

/// Observable board signals, including the host drive applied to GPIO pins.
pub trait BoardSignals {
    fn signal_names(&self) -> Vec<(&str, u8)> {
        Vec::new()
    }

    /// Drain UART TX buffer. `index` selects the port.
    /// RP2040: 0=UART0, 1=UART1. ATmega328P: 0=USART0.
    /// Out-of-range index returns an empty Vec.
    fn drain_uart_tx(&mut self, _index: u8) -> Vec<u8> {
        Vec::new()
    }

    /// Query LED states. Board-dependent LED configuration.
    fn led_states(&self) -> LedStates {
        LedStates::None
    }

    /// Pad transitions inside the last step, in (tick, levels, output enables) order.
    /// The caller samples the final boundary separately.
    fn gpio_step_edges(&self) -> &[(u64, u64, u64)] {
        &[]
    }

    /// Additional 64-bit bank, starting at GPIO 64.
    fn gpio_upper_levels(&self) -> u64 {
        0
    }
    fn gpio_upper_state(&self) -> Option<GpioSnapshot> {
        None
    }
    fn external_gpio_upper(&self) -> GpioDrive {
        GpioDrive::default()
    }
    fn gpio_output_state(&self) -> GpioSnapshot {
        GpioSnapshot {
            output: 0,
            output_enable: 0,
            pin_count: 0,
        }
    }

    /// What the chip applies to a pad, without the host drive. Boards that do not report
    /// their pull resistors return `Floating` for a pad that is not an output.
    fn pad_drive(&self, pin: u8) -> PadDrive {
        let state = match pin {
            0..64 => self.gpio_output_state(),
            _ => match self.gpio_upper_state() {
                Some(state) => state,
                None => return PadDrive::Floating,
            },
        };
        let bit = 1u64 << (pin % 64);
        if state.output_enable & bit == 0 {
            return PadDrive::Floating;
        }
        PadDrive::output(state.output & bit != 0)
    }

    /// Functions that firmware can select for a pin, at most 32. The list does
    /// not change while the board runs. Empty when the board does not describe them.
    fn pin_functions(&self, _pin: u8) -> Vec<PinFunction> {
        Vec::new()
    }
    /// The settings in effect, as a bit mask over [`Self::pin_functions`].
    /// This is the multiplexer setting: it does not tell whether the peripheral runs.
    fn selected_pin_functions(&self, _pin: u8) -> u32 {
        0
    }

    /// The WS2812 chain that the user wired.
    fn strip_frame(&self) -> Option<Framebuffer<'_>> {
        None
    }
    /// The WS2812 LEDs on the board itself.
    fn board_pixels(&self) -> Option<Framebuffer<'_>> {
        None
    }
    fn framebuffer(&self) -> Option<Framebuffer<'_>> {
        None
    }
    fn bus_components(&self) -> Vec<BusComponentInfo> {
        Vec::new()
    }

    /// Effective pad levels after output enable and external input resolution.
    fn gpio_pad_levels(&self) -> Option<u64> {
        None
    }
    /// Host GPIO stimulus, excluding board wiring and external circuits.
    fn external_gpio_drive(&self) -> GpioDrive {
        GpioDrive::default()
    }
    /// Analog voltage driven onto a board pin, independent of host stimulus.
    fn analog_output_millivolts(&self, _pin: u8) -> Option<u32> {
        None
    }
    /// Last host-injected ADC input in mV since board construction; host inputs survive warm reset.
    fn host_adc_millivolts(&self, _channel: u8) -> Option<u32> {
        None
    }
    fn uart_tx_line_config(&self, _port: u8) -> Option<UartLineConfig> {
        None
    }
    fn uart_rx_line_config(&self, _port: u8) -> Option<UartLineConfig> {
        None
    }
    fn pin_by_name(&self, name: &str) -> Option<u8> {
        default_pin_by_name(name)
    }
    fn pin_label(&self, pin: u8) -> String {
        format!("gpio{pin}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Dummy;
    impl BoardInput for Dummy {}
    impl BoardSignals for Dummy {}
    #[test]
    fn defaults_are_non_capable_and_names_are_mcu_numbers() {
        let mut board = Dummy;
        assert!(!board.bus_component_support());
        assert!(board.bus_components().is_empty());
        let spec = "spi-echo,sck=A,miso=B".parse().unwrap();
        assert_eq!(
            board.attach_bus_component(&spec),
            Err(InputError::Unsupported("SPI/I2C components".into()))
        );
        assert_eq!(board.input_capabilities(), InputCapabilities::default());
        assert!(matches!(
            board.drive_gpio(0, Some(true)),
            Err(InputError::Unsupported(_))
        ));
        assert_eq!(board.gpio_pad_levels(), None);
        assert_eq!(board.host_adc_millivolts(0), None);
        assert_eq!(board.pin_by_name("GpIo_42"), Some(42));
        assert_eq!(board.pin_by_name("P3"), Some(3));
        assert_eq!(board.pin_by_name("D3"), None);
        assert_eq!(board.pin_label(3), "gpio3");
    }
}
