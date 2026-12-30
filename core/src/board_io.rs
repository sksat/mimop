use crate::bus_component::{BusComponentInfo, BusComponentSpec};
use crate::fault::{Fault, FaultCapabilities};
use std::fmt;

/// One board-held host stimulus layer, independent of circuit and fixed wiring.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpioDrive {
    /// Pins for which the host specifies a level.
    pub drive: u64,
    /// High pins within the host-driven mask.
    pub level: u64,
}

/// Inputs a board can apply truthfully through its current SoC model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputCapabilities {
    /// SoC pins that accept host GPIO drive.
    pub gpio_drive_mask: u64,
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
        if self.address == 0 {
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
    fn button_gpio_mask(&self) -> u64 {
        0
    }
    fn framebuffer(&self) -> Option<Framebuffer<'_>> {
        None
    }
    fn i2c_transfer(&mut self, _transfer: I2cTransfer) -> Result<(), InputError> {
        Err(InputError::Unsupported("I2C master input".into()))
    }
    fn take_i2c_result(&mut self) -> Option<I2cResult> {
        None
    }

    fn usb(&mut self) -> Option<&mut dyn crate::usb::UsbHost> {
        None
    }
    /// The Ethernet connector, on boards that have one.
    fn ethernet(&mut self) -> Option<&mut dyn crate::ethernet::EthernetHost> {
        None
    }
    /// Whether `attach_bus_component` is supported.
    fn bus_component_support(&self) -> bool {
        false
    }
    fn attach_bus_component(&mut self, _spec: &BusComponentSpec) -> Result<usize, InputError> {
        Err(InputError::Unsupported("SPI/I2C components".into()))
    }
    fn bus_components(&self) -> Vec<BusComponentInfo> {
        Vec::new()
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
    fn set_button(&mut self, _name: &str, _pressed: bool) -> Result<(), InputError> {
        Err(InputError::Unsupported("button".into()))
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

/// Sampled board signals; the GPIO drive is only the host stimulus layer.
pub trait BoardSignals {
    /// Effective pad levels after output enable and external input resolution.
    fn gpio_pad_levels(&self) -> Option<u64> {
        None
    }
    /// Host GPIO stimulus, excluding board wiring and external circuits.
    fn external_gpio_drive(&self) -> GpioDrive {
        GpioDrive::default()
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
