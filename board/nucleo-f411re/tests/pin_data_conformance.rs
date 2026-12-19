use essiun_stm32f411::{af::Signal, chip::F4Chip, chip::Stm32f411 as Chip, gpio::PortId};
const PACKAGE: &str = "mcu/STM32F411R(C-E)Tx.xml";
const MODES: &str = "mcu/IP/GPIO-STM32F411_gpio_v1_0_Modes.xml";
include!("support/pin_data.rs");
