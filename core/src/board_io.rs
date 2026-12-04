use std::fmt;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpioDrive {
    pub drive: u64,
    pub level: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InputCapabilities {
    pub gpio_drive_mask: u64,
    pub buttons: Vec<String>,
    pub adc_channels: u32,
    pub paced_uart_ports: u8,
    pub reset: bool,
}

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

pub trait BoardInput {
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
    fn reset(&mut self) -> Result<(), InputError> {
        Err(InputError::Unsupported("reset".into()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UartLineConfig {
    pub bit_ticks_num: u64,
    pub bit_ticks_den: u64,
    pub data_bits: u8,
    pub parity: UartParity,
    pub stop_bits: u8,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UartParity {
    None,
    Even,
    Odd,
}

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

pub trait BoardSignals {
    fn gpio_pad_levels(&self) -> Option<u64> {
        None
    }
    fn external_gpio_drive(&self) -> GpioDrive {
        GpioDrive::default()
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
        assert_eq!(board.input_capabilities(), InputCapabilities::default());
        assert!(matches!(
            board.drive_gpio(0, Some(true)),
            Err(InputError::Unsupported(_))
        ));
        assert_eq!(board.gpio_pad_levels(), None);
        assert_eq!(board.pin_by_name("GpIo_42"), Some(42));
        assert_eq!(board.pin_by_name("P3"), Some(3));
        assert_eq!(board.pin_by_name("D3"), None);
        assert_eq!(board.pin_label(3), "gpio3");
    }
}
