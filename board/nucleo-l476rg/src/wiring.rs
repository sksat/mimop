//! UM1724 MB1136 and the STM32L476RG LQFP64 package.
pub const MCU_USER_NAME: &str = "STM32L476RGTx";
pub const MCU_PACKAGE: &str = "LQFP64";
pub const VCP_TX_SIGNAL: &str = "USART2_TX";
pub const VCP_RX_SIGNAL: &str = "USART2_RX";
pub const VCP_TX_LABEL: &str = "USART_TX";
pub const VCP_RX_LABEL: &str = "USART_RX";
pub const LED_SIGNAL: &str = "GPIO_Output";
pub const LED_LABEL: &str = "LD2 [green Led]";
pub const BUTTON_SIGNAL: &str = "GPXTI13";
pub const LED_PIN: u8 = 5;
pub const BUTTON_PIN: u8 = 45;
pub const VCP_TX_PIN: u8 = 2;
pub const VCP_RX_PIN: u8 = 3;

pub struct FixedPin {
    pub gpio: &'static str,
    pub function: &'static str,
    pub position: u8,
}
pub const FIXED_PINS: &[FixedPin] = &[
    FixedPin {
        gpio: "PA5",
        function: "LD2",
        position: 21,
    },
    FixedPin {
        gpio: "PC13",
        function: "B1",
        position: 2,
    },
    FixedPin {
        gpio: "PA2",
        function: "VCP TX",
        position: 16,
    },
    FixedPin {
        gpio: "PA3",
        function: "VCP RX",
        position: 17,
    },
    FixedPin {
        gpio: "PC14",
        function: "X2 IN",
        position: 3,
    },
    FixedPin {
        gpio: "PC15",
        function: "X2 OUT",
        position: 4,
    },
];
