/// Static board metadata: name, flash size, pin mapping.
///
/// This trait defines only static, declarative data about a board's fixed wiring.
/// Runtime behavior (LED observation, USB attach, BOOTSEL) belongs to each
/// board crate's own System type, NOT here.
///
/// Design rationale: DESIGN.md §7.1 specifies board profiles as static layers
/// baked into WASM at build time. Behavior hooks were removed because:
/// - LED implementations vary (GPIO direct, CYW43 WL_GPIO, multiple LEDs, none)
/// - USB attach varies (GPIO24 on Pico, CYW43 WL_GPIO2 on Pico W)
/// - These require board-owned state that doesn't fit a shared SoC-level trait
pub trait BoardMeta {
    const NAME: &'static str;
    /// Informational only — actual XIP size is hardcoded in SoC bus (2MB).
    /// Will be plumbed to SoC constructor when custom boards need different sizes.
    const FLASH_SIZE: usize;
    const PIN_MAP: &'static [PinMapping];
}

/// Physical pin function on a board header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinFunction {
    /// General-purpose GPIO pin.
    Gpio(u8),
    /// GPIO pin with ADC capability. (gpio_number, adc_channel)
    GpioAdc(u8, u8),
    /// 3.3V power output.
    Power3v3,
    /// 3.3V regulator enable (input, active high).
    Power3v3En,
    /// VSYS power input (1.8V–5.5V).
    PowerVsys,
    /// USB VBUS (5V).
    Vbus,
    /// Ground.
    Gnd,
    /// RUN pin (active-low reset).
    Run,
    /// ADC voltage reference.
    AdcVref,
}

/// Mapping from physical header pin number to its function.
#[derive(Debug, Clone, Copy)]
pub struct PinMapping {
    pub physical_pin: u8,
    pub function: PinFunction,
}
